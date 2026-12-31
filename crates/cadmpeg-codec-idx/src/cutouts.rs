// SPDX-License-Identifier: Apache-2.0
//! 2D profile validation, contour geometry, and exact analytic B-rep extrusion
//! with through-cutout and through-hole subtraction for IDX solids.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::portable::Portable;
use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::pcurve::{
    CirclePcurve, LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::xml::Point2Mm;

pub(crate) const MIN_CURVE_LENGTH_MM: f64 = 1.0e-7;
pub(crate) const CONTOUR_CLOSE_TOL_MM: f64 = 1.0e-3;
pub(crate) const ARC_RADIUS_FIT_REL_TOL: f64 = 1.0e-4;
pub(crate) const CIRCLE_3PT_MIN_AREA: f64 = 1.0e-10;
pub(crate) const MIN_LOOP_AREA_MM2: f64 = 1.0e-10;
pub(crate) const BOUND_DEPTH_TOL_MM: f64 = 1.0e-4;
const GEOM_INTERSECT_TOL_MM: f64 = 1.0e-6;
const ANGLE_SPAN_TOL_RAD: f64 = 1.0e-7;

/// A single oriented 2D boundary segment (line or circular arc) in mm.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Seg2d {
    Line {
        start: Point2Mm,
        end: Point2Mm,
    },
    Arc {
        center: Point2Mm,
        radius: f64,
        start: Point2Mm,
        end: Point2Mm,
        ccw: bool,
        sweep: f64,
    },
}

impl Seg2d {
    pub(crate) fn start(self) -> Point2Mm {
        match self {
            Self::Line { start, .. } | Self::Arc { start, .. } => start,
        }
    }

    pub(crate) fn end(self) -> Point2Mm {
        match self {
            Self::Line { end, .. } | Self::Arc { end, .. } => end,
        }
    }

    pub(crate) fn reversed(self) -> Self {
        match self {
            Self::Line { start, end } => Self::Line {
                start: end,
                end: start,
            },
            Self::Arc {
                center,
                radius,
                start,
                end,
                ccw,
                sweep,
            } => Self::Arc {
                center,
                radius,
                start: end,
                end: start,
                ccw: !ccw,
                sweep,
            },
        }
    }

    fn point_at_angle(center: Point2Mm, radius: f64, angle: f64) -> Point2Mm {
        let point = on_circle(Point2::new(center.x, center.y), radius, angle);
        Point2Mm {
            x: point.u,
            y: point.v,
        }
    }

    fn start_angle(center: Point2Mm, start: Point2Mm) -> f64 {
        (start.y - center.y).atan2(start.x - center.x)
    }

    fn is_angle_on_arc(angle: f64, a_start: f64, sweep: f64, ccw: bool) -> bool {
        let delta = if ccw {
            f64::rem_euclid(angle - a_start, TAU)
        } else {
            f64::rem_euclid(a_start - angle, TAU)
        };
        delta <= sweep + ANGLE_SPAN_TOL_RAD || (TAU - delta) <= ANGLE_SPAN_TOL_RAD
    }

    fn is_angle_strictly_inside_arc(angle: f64, a_start: f64, sweep: f64, ccw: bool) -> bool {
        let delta = if ccw {
            f64::rem_euclid(angle - a_start, TAU)
        } else {
            f64::rem_euclid(a_start - angle, TAU)
        };
        delta > ANGLE_SPAN_TOL_RAD && delta + ANGLE_SPAN_TOL_RAD < sweep
    }

    fn midpoint(self) -> Point2Mm {
        match self {
            Self::Line { start, end } => Point2Mm {
                x: 0.5 * (start.x + end.x),
                y: 0.5 * (start.y + end.y),
            },
            Self::Arc {
                center,
                radius,
                start,
                ccw,
                sweep,
                ..
            } => {
                let a0 = Self::start_angle(center, start);
                let mid = if ccw {
                    a0 + 0.5 * sweep
                } else {
                    a0 - 0.5 * sweep
                };
                Self::point_at_angle(center, radius, mid)
            }
        }
    }
}

/// A parsed 2D profile contour in canonical millimeters.
#[derive(Debug, Clone)]
pub(crate) enum Contour2d {
    FullCircle { center: Point2Mm, radius: f64 },
    ClosedChain(Vec<Seg2d>),
    OpenChain(Vec<Seg2d>),
}

/// A validated closed 2D loop oriented CCW (if outer) or CW (if inner hole).
#[derive(Debug, Clone)]
pub(crate) enum ClosedLoop2d {
    FullCircle { center: Point2Mm, radius: f64 },
    Chain(Vec<Seg2d>),
}

impl ClosedLoop2d {
    pub(crate) fn from_contour(contour: &Contour2d) -> Option<Self> {
        match contour {
            Contour2d::FullCircle { center, radius }
                if center.x.is_finite()
                    && center.y.is_finite()
                    && radius.is_finite()
                    && *radius > MIN_CURVE_LENGTH_MM =>
            {
                Some(Self::FullCircle {
                    center: *center,
                    radius: *radius,
                })
            }
            Contour2d::ClosedChain(segs) if segs.len() >= 2 => {
                let area = signed_loop_area(segs);
                if !area.is_finite() || area.abs() <= MIN_LOOP_AREA_MM2 {
                    return None;
                }
                if !chain_is_closed(segs) || chain_has_self_intersection(segs) {
                    return None;
                }
                Some(Self::Chain(segs.clone()))
            }
            _ => None,
        }
    }

    pub(crate) fn oriented_ccw(&self) -> Self {
        match self {
            Self::FullCircle { .. } => self.clone(),
            Self::Chain(segs) => {
                if signed_loop_area(segs) < 0.0 {
                    Self::Chain(segs.iter().rev().map(|s| s.reversed()).collect())
                } else {
                    Self::Chain(segs.clone())
                }
            }
        }
    }

    pub(crate) fn oriented_cw(&self) -> Self {
        match self {
            Self::FullCircle { .. } => self.clone(),
            Self::Chain(segs) => {
                if signed_loop_area(segs) > 0.0 {
                    Self::Chain(segs.iter().rev().map(|s| s.reversed()).collect())
                } else {
                    Self::Chain(segs.clone())
                }
            }
        }
    }

    pub(crate) fn abs_area(&self) -> f64 {
        match self {
            Self::FullCircle { radius, .. } => std::f64::consts::PI * radius * radius,
            Self::Chain(segs) => signed_loop_area(segs).abs(),
        }
    }

    pub(crate) fn sample_interior_boundary_point(&self) -> Point2Mm {
        match self {
            Self::FullCircle { center, radius } => Point2Mm {
                x: center.x + *radius,
                y: center.y,
            },
            Self::Chain(segs) => segs[0].midpoint(),
        }
    }

    pub(crate) fn bbox(&self) -> [f64; 4] {
        match self {
            Self::FullCircle { center, radius } => [
                center.x - *radius,
                center.y - *radius,
                center.x + *radius,
                center.y + *radius,
            ],
            Self::Chain(segs) => {
                let mut min_x = f64::INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                for seg in segs {
                    match *seg {
                        Seg2d::Line { start, end } => {
                            min_x = min_x.min(start.x).min(end.x);
                            min_y = min_y.min(start.y).min(end.y);
                            max_x = max_x.max(start.x).max(end.x);
                            max_y = max_y.max(start.y).max(end.y);
                        }
                        Seg2d::Arc {
                            center,
                            radius,
                            start,
                            end,
                            ccw,
                            sweep,
                        } => {
                            min_x = min_x.min(start.x).min(end.x);
                            min_y = min_y.min(start.y).min(end.y);
                            max_x = max_x.max(start.x).max(end.x);
                            max_y = max_y.max(start.y).max(end.y);
                            let a0 = Seg2d::start_angle(center, start);
                            for cardinal in [
                                0.0,
                                std::f64::consts::FRAC_PI_2,
                                std::f64::consts::PI,
                                -std::f64::consts::FRAC_PI_2,
                            ] {
                                if Seg2d::is_angle_on_arc(cardinal, a0, sweep, ccw) {
                                    let p = Seg2d::point_at_angle(center, radius, cardinal);
                                    min_x = min_x.min(p.x);
                                    min_y = min_y.min(p.y);
                                    max_x = max_x.max(p.x);
                                    max_y = max_y.max(p.y);
                                }
                            }
                        }
                    }
                }
                [min_x, min_y, max_x, max_y]
            }
        }
    }

    pub(crate) fn contains_point_strictly(&self, p: Point2Mm) -> bool {
        match self {
            Self::FullCircle { center, radius } => {
                dist_2d(p, *center) + GEOM_INTERSECT_TOL_MM < *radius
            }
            Self::Chain(segs) => {
                // Reject points lying on or within tolerance of the boundary.
                for seg in segs {
                    if point_distance_to_seg(p, *seg) <= GEOM_INTERSECT_TOL_MM {
                        return false;
                    }
                }
                // Exact winding number via signed angle sum across each segment.
                let mut angle_sum = 0.0;
                for seg in segs {
                    match *seg {
                        Seg2d::Line { start, end } => {
                            let ax = start.x - p.x;
                            let ay = start.y - p.y;
                            let bx = end.x - p.x;
                            let by = end.y - p.y;
                            angle_sum += (ax * by - ay * bx).atan2(ax * bx + ay * by);
                        }
                        Seg2d::Arc {
                            center,
                            radius,
                            start,
                            ccw,
                            sweep,
                            ..
                        } => {
                            // Subdivide arc finely enough to keep chord sagitta small relative to dist.
                            let raw_steps = (sweep / 0.2).ceil();
                            let steps: u32 = if raw_steps <= 4.0 {
                                4
                            } else if raw_steps >= 64.0 {
                                64
                            } else {
                                let mut s: u32 = 4;
                                while f64::from(s) < raw_steps && s < 64 {
                                    s = s.checked_add(1).unwrap_or(64);
                                }
                                s
                            };
                            let a0 = Seg2d::start_angle(center, start);
                            let dt = if ccw {
                                sweep / f64::from(steps)
                            } else {
                                -sweep / f64::from(steps)
                            };
                            let mut prev = start;
                            for k in 1..=steps {
                                let next =
                                    Seg2d::point_at_angle(center, radius, a0 + dt * f64::from(k));
                                let ax = prev.x - p.x;
                                let ay = prev.y - p.y;
                                let bx = next.x - p.x;
                                let by = next.y - p.y;
                                angle_sum += (ax * by - ay * bx).atan2(ax * bx + ay * by);
                                prev = next;
                            }
                        }
                    }
                }
                let winding = (angle_sum / TAU).round();
                winding.abs() >= 0.5
            }
        }
    }

    /// Returns `true` if `inner` lies strictly inside `self` with no boundary
    /// contact or intersection.
    pub(crate) fn strictly_contains_loop(&self, inner: &Self) -> bool {
        let [ox0, oy0, ox1, oy1] = self.bbox();
        let [ix0, iy0, ix1, iy1] = inner.bbox();
        if ix0 <= ox0 + GEOM_INTERSECT_TOL_MM
            || iy0 <= oy0 + GEOM_INTERSECT_TOL_MM
            || ix1 >= ox1 - GEOM_INTERSECT_TOL_MM
            || iy1 >= oy1 - GEOM_INTERSECT_TOL_MM
        {
            return false;
        }
        if loops_intersect_or_touch(self, inner) {
            return false;
        }
        let sample = inner.sample_interior_boundary_point();
        self.contains_point_strictly(sample) && inner.abs_area() < self.abs_area()
    }

    /// Returns `true` if `self` and `other` have strictly disjoint interiors
    /// and strictly separated boundaries (neither touches, intersects, nor nests).
    pub(crate) fn strictly_disjoint_from(&self, other: &Self) -> bool {
        if loops_intersect_or_touch(self, other) {
            return false;
        }
        let ps = other.sample_interior_boundary_point();
        if self.contains_point_strictly(ps) {
            return false;
        }
        let po = self.sample_interior_boundary_point();
        if other.contains_point_strictly(po) {
            return false;
        }
        true
    }
}

pub(crate) fn dist_2d(a: Point2Mm, b: Point2Mm) -> f64 {
    (b.x - a.x).hypot(b.y - a.y)
}

pub(crate) fn signed_loop_area(segs: &[Seg2d]) -> f64 {
    let mut sum = 0.0;
    for seg in segs {
        let p0 = seg.start();
        let p1 = seg.end();
        sum += 0.5 * (p0.x * p1.y - p1.x * p0.y);
        if let Seg2d::Arc {
            radius, ccw, sweep, ..
        } = *seg
        {
            let seg_area = 0.5 * radius * radius * (sweep - sweep.portable_sin());
            if ccw {
                sum += seg_area;
            } else {
                sum -= seg_area;
            }
        }
    }
    sum
}

pub(crate) fn chain_segments_into_contours(
    mut remaining: Vec<Seg2d>,
    contours: &mut Vec<Contour2d>,
) {
    while !remaining.is_empty() {
        let mut chain = vec![remaining.remove(0)];
        while let (Some(tail), Some(head)) = (
            chain.last().map(|seg| seg.end()),
            chain.first().map(|seg| seg.start()),
        ) {
            if dist_2d(head, tail) <= CONTOUR_CLOSE_TOL_MM {
                break;
            }
            if let Some((idx, flip)) = find_connecting_segment(&remaining, tail) {
                let seg = remaining.remove(idx);
                chain.push(if flip { seg.reversed() } else { seg });
                continue;
            }
            if let Some((idx, flip)) = find_connecting_segment_to_head(&remaining, head) {
                let seg = remaining.remove(idx);
                chain.insert(0, if flip { seg.reversed() } else { seg });
                continue;
            }
            break;
        }
        if let (Some(head), Some(tail)) = (
            chain.first().map(|seg| seg.start()),
            chain.last().map(|seg| seg.end()),
        ) {
            if dist_2d(head, tail) <= CONTOUR_CLOSE_TOL_MM {
                contours.push(Contour2d::ClosedChain(chain));
            } else {
                contours.push(Contour2d::OpenChain(chain));
            }
        }
    }
}

fn find_connecting_segment(segs: &[Seg2d], target: Point2Mm) -> Option<(usize, bool)> {
    for (idx, seg) in segs.iter().enumerate() {
        if dist_2d(seg.start(), target) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, false));
        }
        if dist_2d(seg.end(), target) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, true));
        }
    }
    None
}

fn find_connecting_segment_to_head(segs: &[Seg2d], head: Point2Mm) -> Option<(usize, bool)> {
    for (idx, seg) in segs.iter().enumerate() {
        if dist_2d(seg.end(), head) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, false));
        }
        if dist_2d(seg.start(), head) <= CONTOUR_CLOSE_TOL_MM {
            return Some((idx, true));
        }
    }
    None
}

pub(crate) enum ResolvedArc {
    Segment(Seg2d),
    FullCircle { center: Point2Mm, radius: f64 },
}

pub(crate) fn resolve_arc(
    start: Option<Point2Mm>,
    end: Option<Point2Mm>,
    explicit_center: Option<Point2Mm>,
    radius_mm: Option<f64>,
    ccw: bool,
) -> Option<ResolvedArc> {
    let start = start?;
    let end = end?;
    if let Some(center) = explicit_center {
        let r1 = dist_2d(start, center);
        let r2 = dist_2d(end, center);
        if !r1.is_finite()
            || !r2.is_finite()
            || r1 <= MIN_CURVE_LENGTH_MM
            || r2 <= MIN_CURVE_LENGTH_MM
        {
            return None;
        }
        if (r1 - r2).abs() > ARC_RADIUS_FIT_REL_TOL * r1.max(1.0) {
            return None;
        }
        let radius = 0.5 * (r1 + r2);
        let a1 = (start.y - center.y).atan2(start.x - center.x);
        let a2 = (end.y - center.y).atan2(end.x - center.x);
        let sweep = if ccw {
            f64::rem_euclid(a2 - a1, TAU)
        } else {
            f64::rem_euclid(a1 - a2, TAU)
        };
        if sweep <= MIN_CURVE_LENGTH_MM || (TAU - sweep).abs() <= MIN_CURVE_LENGTH_MM {
            return Some(ResolvedArc::FullCircle { center, radius });
        }
        return Some(ResolvedArc::Segment(Seg2d::Arc {
            center,
            radius,
            start,
            end,
            ccw,
            sweep,
        }));
    }

    let raw_radius = radius_mm?;
    let r_abs = raw_radius.abs();
    if !r_abs.is_finite() || r_abs <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let chord = dx.hypot(dy);
    if !chord.is_finite() || chord <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    let half = 0.5 * chord;
    if half > r_abs * (1.0 + ARC_RADIUS_FIT_REL_TOL) {
        return None;
    }
    let h = (r_abs * r_abs - half * half).max(0.0).sqrt();
    let nx = -dy / chord;
    let ny = dx / chord;
    let major = raw_radius < 0.0;
    let side = if ccw ^ major { 1.0 } else { -1.0 };
    let center = Point2Mm {
        x: 0.5 * (start.x + end.x) + side * h * nx,
        y: 0.5 * (start.y + end.y) + side * h * ny,
    };
    let a1 = (start.y - center.y).atan2(start.x - center.x);
    let a2 = (end.y - center.y).atan2(end.x - center.x);
    let sweep = if ccw {
        f64::rem_euclid(a2 - a1, TAU)
    } else {
        f64::rem_euclid(a1 - a2, TAU)
    };
    if !sweep.is_finite() || sweep <= MIN_CURVE_LENGTH_MM {
        return None;
    }
    Some(ResolvedArc::Segment(Seg2d::Arc {
        center,
        radius: r_abs,
        start,
        end,
        ccw,
        sweep,
    }))
}

pub(crate) fn three_point_circle(
    p1: Option<Point2Mm>,
    p2: Option<Point2Mm>,
    p3: Option<Point2Mm>,
) -> Option<(Point2Mm, f64)> {
    let (Some(p1), Some(p2), Some(p3)) = (p1, p2, p3) else {
        return None;
    };
    let ax = p2.x - p1.x;
    let ay = p2.y - p1.y;
    let bx = p3.x - p1.x;
    let by = p3.y - p1.y;
    let denom = 2.0 * (ax * by - ay * bx);
    if !denom.is_finite() || denom.abs() <= CIRCLE_3PT_MIN_AREA {
        return None;
    }
    let a2 = ax * ax + ay * ay;
    let b2 = bx * bx + by * by;
    let ux = (by * a2 - ay * b2) / denom;
    let uy = (ax * b2 - bx * a2) / denom;
    let radius = ux.hypot(uy);
    let cx = p1.x + ux;
    let cy = p1.y + uy;
    if !(cx.is_finite() && cy.is_finite() && radius.is_finite() && radius > MIN_CURVE_LENGTH_MM) {
        return None;
    }
    Some((Point2Mm { x: cx, y: cy }, radius))
}

fn chain_is_closed(segs: &[Seg2d]) -> bool {
    let n = segs.len();
    if n < 2 {
        return false;
    }
    for (i, seg) in segs.iter().enumerate() {
        let Some(next_idx) = i.checked_add(1).and_then(|v| v.checked_rem(n)) else {
            return false;
        };
        if dist_2d(seg.end(), segs[next_idx].start()) > CONTOUR_CLOSE_TOL_MM {
            return false;
        }
    }
    true
}

fn chain_has_self_intersection(segs: &[Seg2d]) -> bool {
    let n = segs.len();
    for i in 0..n {
        let Some(start_j) = i.checked_add(1) else {
            continue;
        };
        for j in start_j..n {
            let adjacent = j == start_j || (i == 0 && j.checked_add(1) == Some(n));
            if adjacent {
                if segments_overlap_beyond_shared_vertex(segs[i], segs[j]) {
                    return true;
                }
            } else if segments_intersect_or_touch(segs[i], segs[j]) {
                return true;
            }
        }
    }
    false
}

fn segments_overlap_beyond_shared_vertex(a: Seg2d, b: Seg2d) -> bool {
    match (a, b) {
        (Seg2d::Line { start: a0, end: a1 }, Seg2d::Line { start: b0, end: b1 }) => {
            let dax = a1.x - a0.x;
            let day = a1.y - a0.y;
            let dbx = b1.x - b0.x;
            let dby = b1.y - b0.y;
            let la = dax.hypot(day);
            let lb = dbx.hypot(dby);
            if la <= MIN_CURVE_LENGTH_MM || lb <= MIN_CURVE_LENGTH_MM {
                return true;
            }
            let cross = (dax * dby - day * dbx).abs() / (la * lb);
            let dot = (dax * dbx + day * dby) / (la * lb);
            // Folded back onto itself along the same line.
            cross <= ANGLE_SPAN_TOL_RAD && dot < -0.5
        }
        _ => false,
    }
}

fn loops_intersect_or_touch(a: &ClosedLoop2d, b: &ClosedLoop2d) -> bool {
    match (a, b) {
        (
            ClosedLoop2d::FullCircle {
                center: c1,
                radius: r1,
            },
            ClosedLoop2d::FullCircle {
                center: c2,
                radius: r2,
            },
        ) => {
            let d = dist_2d(*c1, *c2);
            let sum = r1 + r2;
            let diff = (r1 - r2).abs();
            // Circles intersect or touch if |r1-r2| - tol <= d <= r1+r2 + tol.
            d + GEOM_INTERSECT_TOL_MM >= diff && d <= sum + GEOM_INTERSECT_TOL_MM
        }
        (ClosedLoop2d::FullCircle { center, radius }, ClosedLoop2d::Chain(segs))
        | (ClosedLoop2d::Chain(segs), ClosedLoop2d::FullCircle { center, radius }) => segs
            .iter()
            .any(|seg| segment_touches_circle(*seg, *center, *radius)),
        (ClosedLoop2d::Chain(sa), ClosedLoop2d::Chain(sb)) => sa.iter().any(|a_seg| {
            sb.iter()
                .any(|b_seg| segments_intersect_or_touch(*a_seg, *b_seg))
        }),
    }
}

fn segment_touches_circle(seg: Seg2d, center: Point2Mm, radius: f64) -> bool {
    match seg {
        Seg2d::Line { start, end } => {
            let min_d = point_distance_to_line_segment(center, start, end);
            let d0 = dist_2d(center, start);
            let d1 = dist_2d(center, end);
            let max_d = d0.max(d1);
            min_d <= radius + GEOM_INTERSECT_TOL_MM && max_d + GEOM_INTERSECT_TOL_MM >= radius
        }
        Seg2d::Arc {
            center: c2,
            radius: r2,
            start,
            ccw,
            sweep,
            ..
        } => {
            let d = dist_2d(center, c2);
            if d <= GEOM_INTERSECT_TOL_MM {
                return (radius - r2).abs() <= GEOM_INTERSECT_TOL_MM;
            }
            if d > radius + r2 + GEOM_INTERSECT_TOL_MM
                || d + GEOM_INTERSECT_TOL_MM < (radius - r2).abs()
            {
                return false;
            }
            let a = (radius * radius - r2 * r2 + d * d) / (2.0 * d);
            // Distance from c2 toward center is d - a.
            let b = d - a;
            let h = (r2 * r2 - b * b).max(0.0).sqrt();
            let ux = (center.x - c2.x) / d;
            let uy = (center.y - c2.y) / d;
            let mx = c2.x + b * ux;
            let my = c2.y + b * uy;
            let a0 = Seg2d::start_angle(c2, start);
            for sign in [-1.0, 1.0] {
                let ix = mx + sign * h * (-uy);
                let iy = my + sign * h * ux;
                let ang = (iy - c2.y).atan2(ix - c2.x);
                if Seg2d::is_angle_on_arc(ang, a0, sweep, ccw) {
                    return true;
                }
            }
            false
        }
    }
}

fn segments_intersect_or_touch(a: Seg2d, b: Seg2d) -> bool {
    match (a, b) {
        (Seg2d::Line { start: p1, end: p2 }, Seg2d::Line { start: p3, end: p4 }) => {
            line_segments_intersect_or_touch(p1, p2, p3, p4)
        }
        (
            Seg2d::Line { start, end },
            Seg2d::Arc {
                center,
                radius,
                start: a_start,
                ccw,
                sweep,
                ..
            },
        )
        | (
            Seg2d::Arc {
                center,
                radius,
                start: a_start,
                ccw,
                sweep,
                ..
            },
            Seg2d::Line { start, end },
        ) => line_segment_intersects_arc(start, end, center, radius, a_start, ccw, sweep),
        (
            Seg2d::Arc {
                center: c1,
                radius: r1,
                start: s1,
                ccw: ccw1,
                sweep: sw1,
                ..
            },
            Seg2d::Arc {
                center: c2,
                radius: r2,
                start: s2,
                ccw: ccw2,
                sweep: sw2,
                ..
            },
        ) => arcs_intersect_or_touch(
            ArcParams {
                center: c1,
                radius: r1,
                start: s1,
                ccw: ccw1,
                sweep: sw1,
            },
            ArcParams {
                center: c2,
                radius: r2,
                start: s2,
                ccw: ccw2,
                sweep: sw2,
            },
        ),
    }
}

fn line_segments_intersect_or_touch(a: Point2Mm, b: Point2Mm, c: Point2Mm, d: Point2Mm) -> bool {
    let orient = |p: Point2Mm, q: Point2Mm, r: Point2Mm| -> f64 {
        (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x)
    };
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    let lab = dist_2d(a, b).max(1.0);
    let lcd = dist_2d(c, d).max(1.0);
    let t1 = GEOM_INTERSECT_TOL_MM * lab;
    let t2 = GEOM_INTERSECT_TOL_MM * lcd;
    if ((o1 > t1 && o2 < -t1) || (o1 < -t1 && o2 > t1))
        && ((o3 > t2 && o4 < -t2) || (o3 < -t2 && o4 > t2))
    {
        return true;
    }
    point_distance_to_line_segment(a, c, d) <= GEOM_INTERSECT_TOL_MM
        || point_distance_to_line_segment(b, c, d) <= GEOM_INTERSECT_TOL_MM
        || point_distance_to_line_segment(c, a, b) <= GEOM_INTERSECT_TOL_MM
        || point_distance_to_line_segment(d, a, b) <= GEOM_INTERSECT_TOL_MM
}

fn line_segment_intersects_arc(
    p0: Point2Mm,
    p1: Point2Mm,
    center: Point2Mm,
    radius: f64,
    arc_start: Point2Mm,
    ccw: bool,
    sweep: f64,
) -> bool {
    let dx = p1.x - p0.x;
    let dy = p1.y - p0.y;
    let fx = p0.x - center.x;
    let fy = p0.y - center.y;
    let a = dx * dx + dy * dy;
    if a <= MIN_CURVE_LENGTH_MM * MIN_CURVE_LENGTH_MM {
        return point_distance_to_seg(
            p0,
            Seg2d::Arc {
                center,
                radius,
                start: arc_start,
                end: arc_start,
                ccw,
                sweep,
            },
        ) <= GEOM_INTERSECT_TOL_MM;
    }
    let b = 2.0 * (fx * dx + fy * dy);
    let c = fx * fx + fy * fy - radius * radius;
    let disc = b * b - 4.0 * a * c;
    let a0 = Seg2d::start_angle(center, arc_start);
    let t_tol = GEOM_INTERSECT_TOL_MM / a.sqrt();
    if disc >= -4.0 * a * GEOM_INTERSECT_TOL_MM * radius.max(1.0) {
        let sqrt_disc = disc.max(0.0).sqrt();
        for t in [(-b - sqrt_disc) / (2.0 * a), (-b + sqrt_disc) / (2.0 * a)] {
            if t >= -t_tol && t <= 1.0 + t_tol {
                let tc = t.clamp(0.0, 1.0);
                let px = p0.x + tc * dx;
                let py = p0.y + tc * dy;
                let ang = (py - center.y).atan2(px - center.x);
                if Seg2d::is_angle_on_arc(ang, a0, sweep, ccw) {
                    return true;
                }
            }
        }
    }
    // Check endpoints near arc.
    let arc_end = Seg2d::point_at_angle(center, radius, if ccw { a0 + sweep } else { a0 - sweep });
    point_distance_to_line_segment(arc_start, p0, p1) <= GEOM_INTERSECT_TOL_MM
        || point_distance_to_line_segment(arc_end, p0, p1) <= GEOM_INTERSECT_TOL_MM
}

#[derive(Clone, Copy)]
struct ArcParams {
    center: Point2Mm,
    radius: f64,
    start: Point2Mm,
    ccw: bool,
    sweep: f64,
}

fn arcs_intersect_or_touch(a: ArcParams, b: ArcParams) -> bool {
    let d = dist_2d(a.center, b.center);
    let a1_start = Seg2d::start_angle(a.center, a.start);
    let a2_start = Seg2d::start_angle(b.center, b.start);
    if d <= GEOM_INTERSECT_TOL_MM {
        if (a.radius - b.radius).abs() > GEOM_INTERSECT_TOL_MM {
            return false;
        }
        let a1_end = if a.ccw {
            a1_start + a.sweep
        } else {
            a1_start - a.sweep
        };
        let a2_end = if b.ccw {
            a2_start + b.sweep
        } else {
            a2_start - b.sweep
        };
        return Seg2d::is_angle_on_arc(a1_start, a2_start, b.sweep, b.ccw)
            || Seg2d::is_angle_on_arc(a1_end, a2_start, b.sweep, b.ccw)
            || Seg2d::is_angle_on_arc(a2_start, a1_start, a.sweep, a.ccw)
            || Seg2d::is_angle_on_arc(a2_end, a1_start, a.sweep, a.ccw);
    }
    if d > a.radius + b.radius + GEOM_INTERSECT_TOL_MM
        || d + GEOM_INTERSECT_TOL_MM < (a.radius - b.radius).abs()
    {
        return false;
    }
    let dist_a = (a.radius * a.radius - b.radius * b.radius + d * d) / (2.0 * d);
    let h = (a.radius * a.radius - dist_a * dist_a).max(0.0).sqrt();
    let ux = (b.center.x - a.center.x) / d;
    let uy = (b.center.y - a.center.y) / d;
    let mx = a.center.x + dist_a * ux;
    let my = a.center.y + dist_a * uy;
    for sign in [-1.0, 1.0] {
        let ix = mx + sign * h * (-uy);
        let iy = my + sign * h * ux;
        let ang1 = (iy - a.center.y).atan2(ix - a.center.x);
        let ang2 = (iy - b.center.y).atan2(ix - b.center.x);
        if Seg2d::is_angle_on_arc(ang1, a1_start, a.sweep, a.ccw)
            && Seg2d::is_angle_on_arc(ang2, a2_start, b.sweep, b.ccw)
        {
            return true;
        }
    }
    false
}

fn point_distance_to_seg(p: Point2Mm, seg: Seg2d) -> f64 {
    match seg {
        Seg2d::Line { start, end } => point_distance_to_line_segment(p, start, end),
        Seg2d::Arc {
            center,
            radius,
            start,
            ccw,
            sweep,
            ..
        } => {
            let a0 = Seg2d::start_angle(center, start);
            let ang = (p.y - center.y).atan2(p.x - center.x);
            if Seg2d::is_angle_strictly_inside_arc(ang, a0, sweep, ccw) {
                (dist_2d(p, center) - radius).abs()
            } else {
                let end = Seg2d::point_at_angle(
                    center,
                    radius,
                    if ccw { a0 + sweep } else { a0 - sweep },
                );
                dist_2d(p, start).min(dist_2d(p, end))
            }
        }
    }
}

fn point_distance_to_line_segment(p: Point2Mm, a: Point2Mm, b: Point2Mm) -> f64 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len_sq = dx * dx + dy * dy;
    if len_sq <= MIN_CURVE_LENGTH_MM * MIN_CURVE_LENGTH_MM {
        return dist_2d(p, a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len_sq).clamp(0.0, 1.0);
    let qx = a.x + t * dx;
    let qy = a.y + t * dy;
    (p.x - qx).hypot(p.y - qy)
}

/// Checks whether a solid extrusion spanning `z_min..z_max` with `outer` loop
/// and `inner_holes` can be built, returning the built [`BodyId`].
///
/// Every face receives exact analytic geometry (`PlaneSurface` / `CylinderSurface`),
/// exact 2D `LinePcurve` / `CirclePcurve` carriers pointing at the face support
/// surface, classified `FaceLoops::classified(outer, inner)`, and involutive
/// `radial_next` coedge twins (one `Forward` and one `Reversed` per edge).
/// Both `top_surf` and `bot_surf` share `u = (1, 0, 0), n = (0, 0, +1)` with
/// `bot_face.sense = Sense::Reversed` so `(u, v) = (x, y)` directly on both caps.
pub(crate) struct SolidBuilder<'a> {
    pub(crate) ir: &'a mut CadIr,
    pub(crate) point_seq: &'a mut usize,
    pub(crate) vertex_seq: &'a mut usize,
    pub(crate) curve_seq: &'a mut usize,
    pub(crate) pcurve_seq: &'a mut usize,
    pub(crate) edge_seq: &'a mut usize,
    pub(crate) surface_seq: &'a mut usize,
    pub(crate) coedge_seq: &'a mut usize,
    pub(crate) loop_seq: &'a mut usize,
    pub(crate) face_seq: &'a mut usize,
    pub(crate) shell_seq: &'a mut usize,
    pub(crate) region_seq: &'a mut usize,
    pub(crate) body_seq: &'a mut usize,
}

struct LoopExtrudeCtx<'a> {
    z_min: f64,
    z_max: f64,
    shell_id: &'a ShellId,
    bot_surf: &'a SurfaceId,
    top_surf: &'a SurfaceId,
    bot_fid: &'a FaceId,
    top_fid: &'a FaceId,
}

impl SolidBuilder<'_> {
    pub(crate) fn build_extruded_solid(
        &mut self,
        outer: &ClosedLoop2d,
        inner_holes: &[ClosedLoop2d],
        z_min: f64,
        z_max: f64,
        name: Option<String>,
    ) -> Option<BodyId> {
        let height = z_max - z_min;
        if !height.is_finite() || height <= 0.0 {
            return None;
        }
        let outer_ccw = outer.oriented_ccw();
        let inner_cw: Vec<ClosedLoop2d> =
            inner_holes.iter().map(ClosedLoop2d::oriented_cw).collect();

        let body_id = self.next_body_id()?;
        let region_id = self.next_region_id()?;
        let shell_id = self.next_shell_id()?;

        // Shared XY plane frame with +Z normal so (u, v) = (x, y) on both caps.
        let top_plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z_max),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;
        let bot_plane = PlaneSurface::try_new(
            Point3::new(0.0, 0.0, z_min),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .ok()?;
        let top_surf = self.push_surface(SolvedSurfaceGeometry::Plane(top_plane))?;
        let bot_surf = self.push_surface(SolvedSurfaceGeometry::Plane(bot_plane))?;
        let top_fid = self.next_face_id()?;
        let bot_fid = self.next_face_id()?;

        let ctx = LoopExtrudeCtx {
            z_min,
            z_max,
            shell_id: &shell_id,
            bot_surf: &bot_surf,
            top_surf: &top_surf,
            bot_fid: &bot_fid,
            top_fid: &top_fid,
        };
        let mut radial_pairs: Vec<(usize, usize)> = Vec::new();

        let (outer_bot_lid, outer_top_lid) =
            self.emit_loop_extrusion(&outer_ccw, true, &ctx, &mut radial_pairs)?;

        let mut inner_bot_lids = Vec::with_capacity(inner_cw.len());
        let mut inner_top_lids = Vec::with_capacity(inner_cw.len());
        for hole in &inner_cw {
            let (ib, it) = self.emit_loop_extrusion(hole, false, &ctx, &mut radial_pairs)?;
            inner_bot_lids.push(ib);
            inner_top_lids.push(it);
        }

        // Link explicit involutive radial pairs directly on coedges.
        for (a, b) in radial_pairs {
            let id_a = self.ir.geometry.coedges[a].id.clone();
            let id_b = self.ir.geometry.coedges[b].id.clone();
            self.ir.geometry.coedges[a].radial_next = id_b;
            self.ir.geometry.coedges[b].radial_next = id_a;
        }

        self.ir.geometry.faces.push(Face::new(
            bot_fid,
            shell_id.clone(),
            bot_surf,
            Sense::Reversed,
            FaceLoops::classified(outer_bot_lid, inner_bot_lids),
        ));
        self.ir.geometry.faces.push(Face::new(
            top_fid,
            shell_id.clone(),
            top_surf,
            Sense::Forward,
            FaceLoops::classified(outer_top_lid, inner_top_lids),
        ));
        self.ir
            .geometry
            .shells
            .push(Shell::new(shell_id.clone(), region_id.clone()));
        self.ir
            .geometry
            .regions
            .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
        self.ir.geometry.bodies.push(Body {
            name,
            ..Body::new(body_id.clone(), BodyKind::Solid)
        });
        Some(body_id)
    }

    fn emit_loop_extrusion(
        &mut self,
        lp: &ClosedLoop2d,
        is_outer: bool,
        ctx: &LoopExtrudeCtx<'_>,
        radial_pairs: &mut Vec<(usize, usize)>,
    ) -> Option<(LoopId, LoopId)> {
        let LoopExtrudeCtx {
            z_min,
            z_max,
            shell_id,
            bot_surf,
            top_surf,
            bot_fid,
            top_fid,
        } = *ctx;
        let height = z_max - z_min;
        let bot_lid = self.next_loop_id()?;
        let top_lid = self.next_loop_id()?;

        match lp {
            ClosedLoop2d::FullCircle { center, radius } => {
                let seam_x = center.x + *radius;
                let seam_y = center.y;
                let v_bot = self.push_vertex(Point3::new(seam_x, seam_y, z_min))?;
                let v_top = self.push_vertex(Point3::new(seam_x, seam_y, z_max))?;
                let bot_curve = CircleCurve::try_new(
                    Point3::new(center.x, center.y, z_min),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radius,
                )
                .ok()?;
                let top_curve = CircleCurve::try_new(
                    Point3::new(center.x, center.y, z_max),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radius,
                )
                .ok()?;
                let seam_line = LineCurve::try_new(
                    Point3::new(seam_x, seam_y, z_min),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .ok()?;
                let cyl_surf_geom = CylinderSurface::try_new(
                    Point3::new(center.x, center.y, z_min),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    *radius,
                )
                .ok()?;

                let bcid = self.push_curve(SolvedCurveGeometry::Circle(bot_curve))?;
                let tcid = self.push_curve(SolvedCurveGeometry::Circle(top_curve))?;
                let scid = self.push_curve(SolvedCurveGeometry::Line(seam_line))?;
                let e_bot =
                    self.push_bounded_edge(bcid, [0.0, TAU], v_bot.clone(), v_bot.clone())?;
                let e_top =
                    self.push_bounded_edge(tcid, [0.0, TAU], v_top.clone(), v_top.clone())?;
                let e_seam = self.push_bounded_edge(scid, [0.0, height], v_bot, v_top)?;

                let cyl_surf = self.push_surface(SolvedSurfaceGeometry::Cylinder(cyl_surf_geom))?;
                let cyl_fid = self.next_face_id()?;
                let cyl_lid = self.next_loop_id()?;

                let (top_sense, top_against, bot_sense, bot_against, side_sense) = if is_outer {
                    (Sense::Forward, false, Sense::Reversed, true, Sense::Forward)
                } else {
                    (
                        Sense::Reversed,
                        true,
                        Sense::Forward,
                        false,
                        Sense::Reversed,
                    )
                };

                let top_pc = self.push_circle_pcurve_use(
                    top_surf,
                    *center,
                    [1.0, 0.0],
                    *radius,
                    [0.0, TAU],
                    top_against,
                )?;
                let bot_pc = self.push_circle_pcurve_use(
                    bot_surf,
                    *center,
                    [1.0, 0.0],
                    *radius,
                    [0.0, TAU],
                    bot_against,
                )?;
                let top_ce = self.push_coedge_idx(&top_lid, &e_top, top_sense, top_pc)?;
                let bot_ce = self.push_coedge_idx(&bot_lid, &e_bot, bot_sense, bot_pc)?;

                let (c_bot, c_su, c_top, c_sd) = if is_outer {
                    let p_bot = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [1.0, 0.0],
                        [0.0, TAU],
                        false,
                    )?;
                    let p_su = self.push_line_pcurve_use(
                        &cyl_surf,
                        [TAU, 0.0],
                        [0.0, 1.0],
                        [0.0, height],
                        false,
                    )?;
                    let p_top = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, height],
                        [1.0, 0.0],
                        [0.0, TAU],
                        true,
                    )?;
                    let p_sd = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [0.0, 1.0],
                        [0.0, height],
                        true,
                    )?;
                    (
                        self.push_coedge_idx(&cyl_lid, &e_bot, Sense::Forward, p_bot)?,
                        self.push_coedge_idx(&cyl_lid, &e_seam, Sense::Forward, p_su)?,
                        self.push_coedge_idx(&cyl_lid, &e_top, Sense::Reversed, p_top)?,
                        self.push_coedge_idx(&cyl_lid, &e_seam, Sense::Reversed, p_sd)?,
                    )
                } else {
                    let p_bot = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [1.0, 0.0],
                        [0.0, TAU],
                        true,
                    )?;
                    let p_su = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, 0.0],
                        [0.0, 1.0],
                        [0.0, height],
                        false,
                    )?;
                    let p_top = self.push_line_pcurve_use(
                        &cyl_surf,
                        [0.0, height],
                        [1.0, 0.0],
                        [0.0, TAU],
                        false,
                    )?;
                    let p_sd = self.push_line_pcurve_use(
                        &cyl_surf,
                        [TAU, 0.0],
                        [0.0, 1.0],
                        [0.0, height],
                        true,
                    )?;
                    (
                        self.push_coedge_idx(&cyl_lid, &e_bot, Sense::Reversed, p_bot)?,
                        self.push_coedge_idx(&cyl_lid, &e_seam, Sense::Forward, p_su)?,
                        self.push_coedge_idx(&cyl_lid, &e_top, Sense::Forward, p_top)?,
                        self.push_coedge_idx(&cyl_lid, &e_seam, Sense::Reversed, p_sd)?,
                    )
                };

                radial_pairs.push((bot_ce, c_bot));
                radial_pairs.push((top_ce, c_top));
                radial_pairs.push((c_su, c_sd));

                self.push_loop(
                    bot_lid.clone(),
                    bot_fid.clone(),
                    vec![self.coedge_id(bot_ce)],
                )?;
                self.push_loop(
                    top_lid.clone(),
                    top_fid.clone(),
                    vec![self.coedge_id(top_ce)],
                )?;
                self.push_loop(
                    cyl_lid.clone(),
                    cyl_fid.clone(),
                    vec![
                        self.coedge_id(c_bot),
                        self.coedge_id(c_su),
                        self.coedge_id(c_top),
                        self.coedge_id(c_sd),
                    ],
                )?;
                self.ir.geometry.faces.push(Face::new(
                    cyl_fid,
                    shell_id.clone(),
                    cyl_surf,
                    side_sense,
                    FaceLoops::classified(cyl_lid, Vec::new()),
                ));
                Some((bot_lid, top_lid))
            }
            ClosedLoop2d::Chain(segs) => {
                let n = segs.len();
                let mut v_bot = Vec::with_capacity(n);
                let mut v_top = Vec::with_capacity(n);
                let mut e_vert = Vec::with_capacity(n);
                for seg in segs {
                    let p = seg.start();
                    let vb = self.push_vertex(Point3::new(p.x, p.y, z_min))?;
                    let vt = self.push_vertex(Point3::new(p.x, p.y, z_max))?;
                    let vl = LineCurve::try_new(
                        Point3::new(p.x, p.y, z_min),
                        Vector3::new(0.0, 0.0, 1.0),
                    )
                    .ok()?;
                    let vcid = self.push_curve(SolvedCurveGeometry::Line(vl))?;
                    let ev = self.push_bounded_edge(vcid, [0.0, height], vb.clone(), vt.clone())?;
                    v_bot.push(vb);
                    v_top.push(vt);
                    e_vert.push(ev);
                }

                let mut top_coedges = Vec::with_capacity(n);
                let mut bot_coedges_fwd = Vec::with_capacity(n);
                let mut side_left_coedges = Vec::with_capacity(n);
                let mut side_right_coedges = Vec::with_capacity(n);

                for (i, &seg) in segs.iter().enumerate() {
                    let next = i.checked_add(1)?.checked_rem(n)?;
                    match seg {
                        Seg2d::Line { start, end } => {
                            let dx = end.x - start.x;
                            let dy = end.y - start.y;
                            let len = dx.hypot(dy);
                            if !len.is_finite() || len <= MIN_CURVE_LENGTH_MM {
                                return None;
                            }
                            let tx = dx / len;
                            let ty = dy / len;
                            let bl = LineCurve::try_new(
                                Point3::new(start.x, start.y, z_min),
                                Vector3::new(tx, ty, 0.0),
                            )
                            .ok()?;
                            let tl = LineCurve::try_new(
                                Point3::new(start.x, start.y, z_max),
                                Vector3::new(tx, ty, 0.0),
                            )
                            .ok()?;
                            let bcid = self.push_curve(SolvedCurveGeometry::Line(bl))?;
                            let tcid = self.push_curve(SolvedCurveGeometry::Line(tl))?;
                            let e_bot = self.push_bounded_edge(
                                bcid,
                                [0.0, len],
                                v_bot[i].clone(),
                                v_bot[next].clone(),
                            )?;
                            let e_top = self.push_bounded_edge(
                                tcid,
                                [0.0, len],
                                v_top[i].clone(),
                                v_top[next].clone(),
                            )?;
                            // Plane frame: u = tangent, normal = outward right-hand normal, v = +Z.
                            let side_plane = PlaneSurface::try_new(
                                Point3::new(start.x, start.y, z_min),
                                Vector3::new(ty, -tx, 0.0),
                                Vector3::new(tx, ty, 0.0),
                            )
                            .ok()?;
                            let side_surf =
                                self.push_surface(SolvedSurfaceGeometry::Plane(side_plane))?;
                            let side_fid = self.next_face_id()?;
                            let side_lid = self.next_loop_id()?;

                            let top_pc = self.push_line_pcurve_use(
                                top_surf,
                                [start.x, start.y],
                                [tx, ty],
                                [0.0, len],
                                false,
                            )?;
                            let bot_pc = self.push_line_pcurve_use(
                                bot_surf,
                                [start.x, start.y],
                                [tx, ty],
                                [0.0, len],
                                true,
                            )?;
                            let top_ce =
                                self.push_coedge_idx(&top_lid, &e_top, Sense::Forward, top_pc)?;
                            let bot_ce =
                                self.push_coedge_idx(&bot_lid, &e_bot, Sense::Reversed, bot_pc)?;

                            let p_sb = self.push_line_pcurve_use(
                                &side_surf,
                                [0.0, 0.0],
                                [1.0, 0.0],
                                [0.0, len],
                                false,
                            )?;
                            let p_sr = self.push_line_pcurve_use(
                                &side_surf,
                                [len, 0.0],
                                [0.0, 1.0],
                                [0.0, height],
                                false,
                            )?;
                            let p_st = self.push_line_pcurve_use(
                                &side_surf,
                                [0.0, height],
                                [1.0, 0.0],
                                [0.0, len],
                                true,
                            )?;
                            let p_sl = self.push_line_pcurve_use(
                                &side_surf,
                                [0.0, 0.0],
                                [0.0, 1.0],
                                [0.0, height],
                                true,
                            )?;
                            let c_sb =
                                self.push_coedge_idx(&side_lid, &e_bot, Sense::Forward, p_sb)?;
                            let c_sr = self.push_coedge_idx(
                                &side_lid,
                                &e_vert[next],
                                Sense::Forward,
                                p_sr,
                            )?;
                            let c_st =
                                self.push_coedge_idx(&side_lid, &e_top, Sense::Reversed, p_st)?;
                            let c_sl =
                                self.push_coedge_idx(&side_lid, &e_vert[i], Sense::Reversed, p_sl)?;

                            radial_pairs.push((bot_ce, c_sb));
                            radial_pairs.push((top_ce, c_st));
                            self.push_loop(
                                side_lid.clone(),
                                side_fid.clone(),
                                vec![
                                    self.coedge_id(c_sb),
                                    self.coedge_id(c_sr),
                                    self.coedge_id(c_st),
                                    self.coedge_id(c_sl),
                                ],
                            )?;
                            self.ir.geometry.faces.push(Face::new(
                                side_fid,
                                shell_id.clone(),
                                side_surf,
                                Sense::Forward,
                                FaceLoops::classified(side_lid, Vec::new()),
                            ));

                            top_coedges.push(top_ce);
                            bot_coedges_fwd.push(bot_ce);
                            side_left_coedges.push(c_sl);
                            side_right_coedges.push(c_sr);
                        }
                        Seg2d::Arc {
                            center,
                            radius,
                            start,
                            ccw,
                            sweep,
                            ..
                        } => {
                            let a_start = Seg2d::start_angle(center, start);
                            let a_min = if ccw { a_start } else { a_start - sweep };
                            let (sin_a, cos_a) = a_min.portable_sin_cos();
                            let ref_dir = [cos_a, sin_a];
                            let (v_b_s, v_b_e, v_t_s, v_t_e) = if ccw {
                                (&v_bot[i], &v_bot[next], &v_top[i], &v_top[next])
                            } else {
                                (&v_bot[next], &v_bot[i], &v_top[next], &v_top[i])
                            };
                            let bc = CircleCurve::try_new(
                                Point3::new(center.x, center.y, z_min),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(ref_dir[0], ref_dir[1], 0.0),
                                radius,
                            )
                            .ok()?;
                            let tc = CircleCurve::try_new(
                                Point3::new(center.x, center.y, z_max),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(ref_dir[0], ref_dir[1], 0.0),
                                radius,
                            )
                            .ok()?;
                            let bcid = self.push_curve(SolvedCurveGeometry::Circle(bc))?;
                            let tcid = self.push_curve(SolvedCurveGeometry::Circle(tc))?;
                            let e_bot = self.push_bounded_edge(
                                bcid,
                                [0.0, sweep],
                                v_b_s.clone(),
                                v_b_e.clone(),
                            )?;
                            let e_top = self.push_bounded_edge(
                                tcid,
                                [0.0, sweep],
                                v_t_s.clone(),
                                v_t_e.clone(),
                            )?;
                            let cyl_geom = CylinderSurface::try_new(
                                Point3::new(center.x, center.y, z_min),
                                Vector3::new(0.0, 0.0, 1.0),
                                Vector3::new(ref_dir[0], ref_dir[1], 0.0),
                                radius,
                            )
                            .ok()?;
                            let cyl_surf =
                                self.push_surface(SolvedSurfaceGeometry::Cylinder(cyl_geom))?;
                            let side_sense = if ccw { Sense::Forward } else { Sense::Reversed };
                            let side_fid = self.next_face_id()?;
                            let side_lid = self.next_loop_id()?;

                            let (top_sense, top_against, bot_sense, bot_against) = if ccw {
                                (Sense::Forward, false, Sense::Reversed, true)
                            } else {
                                (Sense::Reversed, true, Sense::Forward, false)
                            };
                            let top_pc = self.push_circle_pcurve_use(
                                top_surf,
                                center,
                                ref_dir,
                                radius,
                                [0.0, sweep],
                                top_against,
                            )?;
                            let bot_pc = self.push_circle_pcurve_use(
                                bot_surf,
                                center,
                                ref_dir,
                                radius,
                                [0.0, sweep],
                                bot_against,
                            )?;
                            let top_ce =
                                self.push_coedge_idx(&top_lid, &e_top, top_sense, top_pc)?;
                            let bot_ce =
                                self.push_coedge_idx(&bot_lid, &e_bot, bot_sense, bot_pc)?;

                            let (c_sb, c_sr, c_st, c_sl) = if ccw {
                                let p_sb = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, 0.0],
                                    [1.0, 0.0],
                                    [0.0, sweep],
                                    false,
                                )?;
                                let p_sr = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [sweep, 0.0],
                                    [0.0, 1.0],
                                    [0.0, height],
                                    false,
                                )?;
                                let p_st = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, height],
                                    [1.0, 0.0],
                                    [0.0, sweep],
                                    true,
                                )?;
                                let p_sl = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, 0.0],
                                    [0.0, 1.0],
                                    [0.0, height],
                                    true,
                                )?;
                                (
                                    self.push_coedge_idx(&side_lid, &e_bot, Sense::Forward, p_sb)?,
                                    self.push_coedge_idx(
                                        &side_lid,
                                        &e_vert[next],
                                        Sense::Forward,
                                        p_sr,
                                    )?,
                                    self.push_coedge_idx(&side_lid, &e_top, Sense::Reversed, p_st)?,
                                    self.push_coedge_idx(
                                        &side_lid,
                                        &e_vert[i],
                                        Sense::Reversed,
                                        p_sl,
                                    )?,
                                )
                            } else {
                                let p_sb = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, 0.0],
                                    [1.0, 0.0],
                                    [0.0, sweep],
                                    true,
                                )?;
                                let p_sr = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, 0.0],
                                    [0.0, 1.0],
                                    [0.0, height],
                                    false,
                                )?;
                                let p_st = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [0.0, height],
                                    [1.0, 0.0],
                                    [0.0, sweep],
                                    false,
                                )?;
                                let p_sl = self.push_line_pcurve_use(
                                    &cyl_surf,
                                    [sweep, 0.0],
                                    [0.0, 1.0],
                                    [0.0, height],
                                    true,
                                )?;
                                (
                                    self.push_coedge_idx(&side_lid, &e_bot, Sense::Reversed, p_sb)?,
                                    self.push_coedge_idx(
                                        &side_lid,
                                        &e_vert[next],
                                        Sense::Forward,
                                        p_sr,
                                    )?,
                                    self.push_coedge_idx(&side_lid, &e_top, Sense::Forward, p_st)?,
                                    self.push_coedge_idx(
                                        &side_lid,
                                        &e_vert[i],
                                        Sense::Reversed,
                                        p_sl,
                                    )?,
                                )
                            };

                            radial_pairs.push((bot_ce, c_sb));
                            radial_pairs.push((top_ce, c_st));
                            self.push_loop(
                                side_lid.clone(),
                                side_fid.clone(),
                                vec![
                                    self.coedge_id(c_sb),
                                    self.coedge_id(c_sr),
                                    self.coedge_id(c_st),
                                    self.coedge_id(c_sl),
                                ],
                            )?;
                            self.ir.geometry.faces.push(Face::new(
                                side_fid,
                                shell_id.clone(),
                                cyl_surf,
                                side_sense,
                                FaceLoops::classified(side_lid, Vec::new()),
                            ));

                            top_coedges.push(top_ce);
                            bot_coedges_fwd.push(bot_ce);
                            side_left_coedges.push(c_sl);
                            side_right_coedges.push(c_sr);
                        }
                    }
                }

                // Pair vertical edge coedges between adjacent side faces.
                for (i, &right_ce) in side_right_coedges.iter().enumerate() {
                    let next = i.checked_add(1)?.checked_rem(n)?;
                    radial_pairs.push((right_ce, side_left_coedges[next]));
                }

                let top_ids: Vec<CoedgeId> =
                    top_coedges.iter().map(|&idx| self.coedge_id(idx)).collect();
                let bot_ids: Vec<CoedgeId> = bot_coedges_fwd
                    .iter()
                    .rev()
                    .map(|&idx| self.coedge_id(idx))
                    .collect();
                self.push_loop(top_lid.clone(), top_fid.clone(), top_ids)?;
                self.push_loop(bot_lid.clone(), bot_fid.clone(), bot_ids)?;
                Some((bot_lid, top_lid))
            }
        }
    }

    fn coedge_id(&self, idx: usize) -> CoedgeId {
        self.ir.geometry.coedges[idx].id.clone()
    }

    fn push_vertex(&mut self, position: Point3) -> Option<VertexId> {
        let fp = FinitePoint3::new(position)?;
        let pid = self.next_point_id()?;
        let vid = self.next_vertex_id()?;
        self.ir
            .geometry
            .points
            .push(Point::new(pid.clone(), fp, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vid.clone(), pid));
        Some(vid)
    }

    fn push_curve(&mut self, geom: SolvedCurveGeometry) -> Option<CurveId> {
        let cid = self.next_curve_id()?;
        self.ir
            .geometry
            .curves
            .push(Curve::new(cid.clone(), CurveGeometry::Solved(geom)));
        Some(cid)
    }

    fn push_surface(&mut self, geom: SolvedSurfaceGeometry) -> Option<SurfaceId> {
        let sid = self.next_surface_id()?;
        self.ir
            .geometry
            .surfaces
            .push(Surface::new(sid.clone(), SurfaceGeometry::Solved(geom)));
        Some(sid)
    }

    fn push_bounded_edge(
        &mut self,
        curve: CurveId,
        range: [f64; 2],
        start: VertexId,
        end: VertexId,
    ) -> Option<EdgeId> {
        let eid = self.next_edge_id()?;
        let carrier = EdgeCarrier::new(Some(curve), Some(range)).ok()?;
        self.ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(start, end)),
            ..Edge::new(eid.clone(), carrier)
        });
        Some(eid)
    }

    fn push_line_pcurve_use(
        &mut self,
        support: &SurfaceId,
        origin: [f64; 2],
        direction: [f64; 2],
        interval: [f64; 2],
        against: bool,
    ) -> Option<PcurveUse> {
        let line = LinePcurve::try_new(
            Point2::new(origin[0], origin[1]),
            Point2::new(direction[0], direction[1]),
        )
        .ok()?;
        let pcid = self.next_pcurve_id()?;
        let mut form = PcurveGeneralForm::default();
        form.support_surface = Some(support.clone());
        self.ir.geometry.pcurves.push(Pcurve {
            id: pcid.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::General { form },
        });
        PcurveUse::over(pcid, interval, against).ok()
    }

    fn push_circle_pcurve_use(
        &mut self,
        support: &SurfaceId,
        center: Point2Mm,
        ref_dir: [f64; 2],
        radius: f64,
        interval: [f64; 2],
        against: bool,
    ) -> Option<PcurveUse> {
        let y_axis = [-ref_dir[1], ref_dir[0]];
        let circle = CirclePcurve::try_new(
            Point2::new(center.x, center.y),
            Point2::new(ref_dir[0], ref_dir[1]),
            Point2::new(y_axis[0], y_axis[1]),
            radius,
        )
        .ok()?;
        let pcid = self.next_pcurve_id()?;
        let mut form = PcurveGeneralForm::default();
        form.support_surface = Some(support.clone());
        self.ir.geometry.pcurves.push(Pcurve {
            id: pcid.clone(),
            geometry: PcurveGeometry::Circle(circle),
            metadata: PcurveMetadata::General { form },
        });
        PcurveUse::over(pcid, interval, against).ok()
    }

    fn push_coedge_idx(
        &mut self,
        loop_id: &LoopId,
        edge_id: &EdgeId,
        sense: Sense,
        pcurve_use: PcurveUse,
    ) -> Option<usize> {
        let idx = self.ir.geometry.coedges.len();
        let cid = self.next_coedge_id()?;
        self.ir.geometry.coedges.push(Coedge {
            pcurves: vec![pcurve_use],
            ..Coedge::new(cid.clone(), loop_id.clone(), edge_id.clone(), cid, sense)
        });
        Some(idx)
    }

    fn push_loop(
        &mut self,
        loop_id: LoopId,
        face_id: FaceId,
        coedges: Vec<CoedgeId>,
    ) -> Option<()> {
        let ring = LoopRing::new(coedges, Vec::new()).ok()?;
        self.ir.geometry.loops.push(Loop {
            id: loop_id,
            face: face_id,
            boundary: LoopBoundary::Ring(ring),
        });
        Some(())
    }

    fn next_point_id(&mut self) -> Option<PointId> {
        let id = PointId::mint(format!("idx:geometry:point#p{}", self.point_seq)).ok()?;
        *self.point_seq = self.point_seq.checked_add(1)?;
        Some(id)
    }

    fn next_vertex_id(&mut self) -> Option<VertexId> {
        let id = VertexId::mint(format!("idx:geometry:vertex#v{}", self.vertex_seq)).ok()?;
        *self.vertex_seq = self.vertex_seq.checked_add(1)?;
        Some(id)
    }

    fn next_curve_id(&mut self) -> Option<CurveId> {
        let id = CurveId::mint(format!("idx:geometry:curve#c{}", self.curve_seq)).ok()?;
        *self.curve_seq = self.curve_seq.checked_add(1)?;
        Some(id)
    }

    fn next_pcurve_id(&mut self) -> Option<PcurveId> {
        let id = PcurveId::mint(format!("idx:geometry:pcurve#pc{}", self.pcurve_seq)).ok()?;
        *self.pcurve_seq = self.pcurve_seq.checked_add(1)?;
        Some(id)
    }

    fn next_edge_id(&mut self) -> Option<EdgeId> {
        let id = EdgeId::mint(format!("idx:geometry:edge#e{}", self.edge_seq)).ok()?;
        *self.edge_seq = self.edge_seq.checked_add(1)?;
        Some(id)
    }

    fn next_surface_id(&mut self) -> Option<SurfaceId> {
        let id = SurfaceId::mint(format!("idx:geometry:surface#s{}", self.surface_seq)).ok()?;
        *self.surface_seq = self.surface_seq.checked_add(1)?;
        Some(id)
    }

    fn next_coedge_id(&mut self) -> Option<CoedgeId> {
        let id = CoedgeId::mint(format!("idx:geometry:coedge#ce{}", self.coedge_seq)).ok()?;
        *self.coedge_seq = self.coedge_seq.checked_add(1)?;
        Some(id)
    }

    fn next_loop_id(&mut self) -> Option<LoopId> {
        let id = LoopId::mint(format!("idx:geometry:loop#l{}", self.loop_seq)).ok()?;
        *self.loop_seq = self.loop_seq.checked_add(1)?;
        Some(id)
    }

    fn next_face_id(&mut self) -> Option<FaceId> {
        let id = FaceId::mint(format!("idx:geometry:face#f{}", self.face_seq)).ok()?;
        *self.face_seq = self.face_seq.checked_add(1)?;
        Some(id)
    }

    fn next_shell_id(&mut self) -> Option<ShellId> {
        let id = ShellId::mint(format!("idx:geometry:shell#sh{}", self.shell_seq)).ok()?;
        *self.shell_seq = self.shell_seq.checked_add(1)?;
        Some(id)
    }

    fn next_region_id(&mut self) -> Option<RegionId> {
        let id = RegionId::mint(format!("idx:geometry:region#r{}", self.region_seq)).ok()?;
        *self.region_seq = self.region_seq.checked_add(1)?;
        Some(id)
    }

    fn next_body_id(&mut self) -> Option<BodyId> {
        let id = BodyId::mint(format!("idx:geometry:body#b{}", self.body_seq)).ok()?;
        *self.body_seq = self.body_seq.checked_add(1)?;
        Some(id)
    }
}
