// SPDX-License-Identifier: Apache-2.0
//! Bounded 2D CSG booleans (`union`, `difference`, `intersection`), `offset()`,
//! and 2D convex `hull()` lowering into CADIR [`Region2D`] profiles.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use crate::sketch::{
    dist_sq, loops_cross, loops_disjoint, next_wrap, orient, point_segment_dist_sq, signed_area,
    Loop2D, Region2D, GEOM_TOL, MAX_SKETCH_ENTITIES, MAX_SKETCH_LOOPS,
};

/// Maximum segments accepted by the planar-arrangement 2D boolean engine.
// resource-cap: MAX_BOOL2D_SEGMENTS = 2
const MAX_BOOL2D_SEGMENTS: usize = 2_048;

/// Maximum split atomic edges generated during a 2D boolean operation.
// resource-cap: MAX_BOOL2D_EDGES = 2
const MAX_BOOL2D_EDGES: usize = 32_768;

/// Maximum arc subdivisions inserted per corner during rounded `offset(r=...)`.
// resource-cap: MAX_OFFSET_ARC_SEGMENTS = 2
const MAX_OFFSET_ARC_SEGMENTS: usize = 32;

/// Tolerance for deduplicating snapped 2D vertices during arrangement overlay.
const COLLINEAR_TOL: f64 = 1e-9;

/// Absolute margin used when confirming strict hole containment inside an outer loop.
const STRICT_CONTAIN_TOL: f64 = 1e-9;

/// Minimum safety margin for miter spike fallback during polygon offsetting.
const MITER_SAFETY_EPS: f64 = 1e-6;

/// Relative scale factor for snapping intersection vertices during 2D boolean overlay.
const SNAP_SCALE_FACTOR: f64 = 1e-8;

/// Lower bound on 2D boolean vertex snap tolerance.
const MIN_SNAP_TOL: f64 = 1e-10;

/// Parameter-space tolerance for deduplicating split points on a segment `[0, 1]`.
const PARAM_TOL: f64 = 1e-10;

/// Relative tolerance for segment-intersection parameter bounds `[0, 1]`.
const PARAM_MARGIN: f64 = 1e-9;

/// Relative probe offset factor used to sample left/right of an atomic segment.
const PROBE_SCALE_FACTOR: f64 = 1e-5;

/// Binary 2D constructive boolean operator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BoolOp2D {
    Union,
    Difference,
    Intersection,
}

impl BoolOp2D {
    const fn eval(self, in_a: bool, in_b: bool) -> bool {
        match self {
            Self::Union => in_a || in_b,
            Self::Difference => in_a && !in_b,
            Self::Intersection => in_a && in_b,
        }
    }
}

/// 2D `offset()` operation parameters.
#[derive(Debug, Clone, Copy)]
pub(crate) enum OffsetMode {
    /// Rounded offset (`offset(r = ...)`).
    Round(f64),
    /// Sharp miter or beveled offset (`offset(delta = ..., chamfer = ...)`).
    Delta { amount: f64, chamfer: bool },
}

impl OffsetMode {
    pub(crate) const fn amount(self) -> f64 {
        match self {
            Self::Round(r) => r,
            Self::Delta { amount, .. } => amount,
        }
    }
}

/// Returns `true` if point `p` lies strictly inside region `r` (inside outer,
/// outside all holes).
pub(crate) fn point_in_region(p: [f64; 2], r: &Region2D) -> bool {
    r.outer.contains_point(p) && !r.holes.iter().any(|h| h.contains_point(p))
}

fn point_in_regions(p: [f64; 2], regions: &[Region2D]) -> bool {
    regions.iter().any(|r| point_in_region(p, r))
}

/// Exact union of sibling 2D regions (preserving exact circles/ellipses when
/// all regions are disjoint, otherwise merging via planar arrangement).
pub(crate) fn union_regions(regions: Vec<Region2D>, segments: usize) -> Option<Vec<Region2D>> {
    if regions.is_empty() {
        return Some(Vec::new());
    }
    if regions.len() == 1 || crate::sketch::regions_are_disjoint(&regions) {
        return Some(regions);
    }
    let mut acc = vec![regions[0].clone()];
    for next in &regions[1..] {
        acc = boolean_regions(&acc, std::slice::from_ref(next), BoolOp2D::Union, segments)?;
    }
    Some(acc)
}

/// Computes `A <op> B` for 2D region sets, preserving exact `Circle`/`Ellipse`
/// curves for strict hole punching and disjoint unions.
pub(crate) fn boolean_regions(
    a: &[Region2D],
    b: &[Region2D],
    op: BoolOp2D,
    segments: usize,
) -> Option<Vec<Region2D>> {
    match op {
        BoolOp2D::Union => {
            if a.is_empty() {
                return Some(b.to_vec());
            }
            if b.is_empty() {
                return Some(a.to_vec());
            }
            if all_pairs_disjoint(a, b) {
                let mut out = a.to_vec();
                out.extend_from_slice(b);
                return Some(out);
            }
        }
        BoolOp2D::Difference => {
            if a.is_empty() || b.is_empty() {
                return Some(a.to_vec());
            }
            if all_pairs_disjoint(a, b) {
                return Some(a.to_vec());
            }
            if let Some(punched) = try_exact_hole_punch(a, b) {
                return Some(punched);
            }
        }
        BoolOp2D::Intersection => {
            if a.is_empty() || b.is_empty() || all_pairs_disjoint(a, b) {
                return Some(Vec::new());
            }
        }
    }

    arrangement_boolean(a, b, op, segments)
}

fn all_pairs_disjoint(a: &[Region2D], b: &[Region2D]) -> bool {
    for ra in a {
        for rb in b {
            if !loops_disjoint(&ra.outer, &rb.outer) {
                return false;
            }
        }
    }
    true
}

/// Exact analytic hole-punching fast path for `difference(A, B)` that preserves
/// exact `Circle` and `Ellipse` loops without discretization whenever every
/// tool region is hole-free and strictly contained inside a target outer loop
/// and strictly disjoint from all existing holes.
fn try_exact_hole_punch(targets: &[Region2D], tools: &[Region2D]) -> Option<Vec<Region2D>> {
    if tools.iter().any(|t| !t.holes.is_empty()) {
        return None;
    }
    let mut out = targets.to_vec();
    for tool in tools {
        // Every tool must be strictly contained inside exactly one target outer
        // and disjoint from that target's existing holes and from every other target.
        let mut host_idx: Option<usize> = None;
        for (i, target) in out.iter().enumerate() {
            if loop_strictly_inside(&tool.outer, &target.outer) {
                if host_idx.is_some() {
                    return None;
                }
                if target.holes.iter().any(|h| !loops_disjoint(&tool.outer, h)) {
                    return None;
                }
                host_idx = Some(i);
            } else if !loops_disjoint(&tool.outer, &target.outer) {
                return None;
            }
        }
        let idx = host_idx?;
        let mut hole = tool.outer.clone();
        hole.ensure_cw();
        out[idx].holes.push(hole);
    }
    Some(out)
}

fn loop_strictly_inside(inner: &Loop2D, outer: &Loop2D) -> bool {
    if outer.abs_area() <= inner.abs_area() + GEOM_TOL {
        return false;
    }
    if loops_cross(inner, outer) {
        return false;
    }
    match inner {
        Loop2D::Circle { center, radius } => {
            if !outer.contains_point_strict(*center, *radius * 0.001 + STRICT_CONTAIN_TOL) {
                return false;
            }
            for k in 0..8 {
                let ang = f64::from(k) * std::f64::consts::FRAC_PI_4;
                let (s, c) = ang.sin_cos();
                let pt = [center[0] + radius * c, center[1] + radius * s];
                if !outer.contains_point_strict(pt, STRICT_CONTAIN_TOL) {
                    return false;
                }
            }
            true
        }
        Loop2D::Ellipse { .. } => {
            let Some(verts) = inner.to_ccw_vertices(16) else {
                return false;
            };
            verts
                .iter()
                .all(|v| outer.contains_point_strict(*v, STRICT_CONTAIN_TOL))
        }
        Loop2D::Polygon { vertices } => vertices
            .iter()
            .all(|v| outer.contains_point_strict(*v, STRICT_CONTAIN_TOL)),
    }
}

/// Computes the 2D convex hull (Andrew's monotone chain) of all input regions.
pub(crate) fn hull_regions_2d(regions: &[Region2D], segments: usize) -> Option<Vec<Region2D>> {
    if regions.is_empty() {
        return Some(Vec::new());
    }
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for reg in regions {
        let verts = reg.outer.to_ccw_vertices(segments)?;
        if pts.len().checked_add(verts.len())? > MAX_SKETCH_ENTITIES {
            return None;
        }
        pts.extend(verts);
    }
    let hull = convex_hull_2d(&pts)?;
    if hull.len() < 3 || signed_area(&hull).abs() <= GEOM_TOL {
        return None;
    }
    Some(vec![Region2D {
        outer: Loop2D::Polygon { vertices: hull },
        holes: Vec::new(),
    }])
}

/// Andrew's monotone chain 2D convex hull returning strictly CCW vertices.
pub(crate) fn convex_hull_2d(points: &[[f64; 2]]) -> Option<Vec<[f64; 2]>> {
    if points.len() < 3 {
        return None;
    }
    let mut sorted = points.to_vec();
    for p in &sorted {
        if !p[0].is_finite() || !p[1].is_finite() {
            return None;
        }
    }
    sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then_with(|| a[1].total_cmp(&b[1])));
    sorted.dedup_by(|a, b| dist_sq(*a, *b) <= GEOM_TOL * GEOM_TOL);
    if sorted.len() < 3 {
        return None;
    }

    let mut lower: Vec<[f64; 2]> = Vec::with_capacity(sorted.len());
    for &p in &sorted {
        while lower.len() >= 2 {
            let n = lower.len();
            if orient(lower[n.checked_sub(2)?], lower[n.checked_sub(1)?], p) <= COLLINEAR_TOL {
                lower.pop();
            } else {
                break;
            }
        }
        lower.push(p);
    }

    let mut upper: Vec<[f64; 2]> = Vec::with_capacity(sorted.len());
    for &p in sorted.iter().rev() {
        while upper.len() >= 2 {
            let n = upper.len();
            if orient(upper[n.checked_sub(2)?], upper[n.checked_sub(1)?], p) <= COLLINEAR_TOL {
                upper.pop();
            } else {
                break;
            }
        }
        upper.push(p);
    }

    lower.pop();
    upper.pop();
    lower.extend(upper);
    if lower.len() < 3 || signed_area(&lower) <= GEOM_TOL {
        return None;
    }
    Some(lower)
}

/// Applies `OpenSCAD` 2D `offset(r=..., delta=..., chamfer=...)` to a region list.
pub(crate) fn offset_regions(
    regions: &[Region2D],
    mode: OffsetMode,
    segments: usize,
) -> Option<Vec<Region2D>> {
    let amount = mode.amount();
    if !amount.is_finite() {
        return None;
    }
    if amount.abs() <= GEOM_TOL {
        return Some(regions.to_vec());
    }
    let mut out = Vec::new();
    for reg in regions {
        out.extend(offset_single_region(reg, mode, segments)?);
    }
    union_regions(out, segments)
}

fn offset_single_region(
    reg: &Region2D,
    mode: OffsetMode,
    segments: usize,
) -> Option<Vec<Region2D>> {
    let amount = mode.amount();
    // Exact circle fast path.
    if reg.holes.is_empty() {
        if let Loop2D::Circle { center, radius } = reg.outer {
            let r_new = radius + amount;
            if r_new <= GEOM_TOL {
                return Some(Vec::new());
            }
            return Some(vec![Region2D {
                outer: Loop2D::Circle {
                    center,
                    radius: r_new,
                },
                holes: Vec::new(),
            }]);
        }
    }

    let outer_verts = reg.outer.to_oriented_vertices(segments, true)?;
    let hole_verts: Vec<Vec<[f64; 2]>> = reg
        .holes
        .iter()
        .map(|h| h.to_oriented_vertices(segments, false))
        .collect::<Option<Vec<_>>>()?;

    // Try fast exact corner-offset ring path first (keeps squares 4-vertex squares!).
    if let Some(fast_outer) = offset_ring(&outer_verts, mode, segments) {
        if !ring_self_intersects(&fast_outer) && signed_area(&fast_outer) > GEOM_TOL {
            let mut new_holes = Vec::new();
            let mut all_holes_ok = true;
            for (h_loop, h_v) in reg.holes.iter().zip(&hole_verts) {
                if let Loop2D::Circle { center, radius } = h_loop {
                    let r_new = radius - amount;
                    if r_new <= GEOM_TOL {
                        continue; // Hole closed completely.
                    }
                    let hole_lp = Loop2D::Circle {
                        center: *center,
                        radius: r_new,
                    };
                    if loop_strictly_inside(
                        &hole_lp,
                        &Loop2D::Polygon {
                            vertices: fast_outer.clone(),
                        },
                    ) {
                        new_holes.push(hole_lp);
                        continue;
                    }
                    all_holes_ok = false;
                    break;
                }
                if let Some(off_h) = offset_ring(h_v, mode, segments) {
                    if !ring_self_intersects(&off_h) && signed_area(&off_h) < -GEOM_TOL {
                        let hole_lp = Loop2D::Polygon { vertices: off_h };
                        if loop_strictly_inside(
                            &hole_lp,
                            &Loop2D::Polygon {
                                vertices: fast_outer.clone(),
                            },
                        ) {
                            new_holes.push(hole_lp);
                            continue;
                        }
                    } else if amount > 0.0 && signed_area(&off_h) >= -GEOM_TOL {
                        // Expanding region closed this hole.
                        continue;
                    }
                }
                all_holes_ok = false;
                break;
            }
            if all_holes_ok {
                return Some(vec![Region2D {
                    outer: Loop2D::Polygon {
                        vertices: fast_outer,
                    },
                    holes: new_holes,
                }]);
            }
        }
    }

    // General fallback via exact boundary band union/difference (handles
    // concave polygons, collapsing necks, merging holes, and disappearing regions).
    let d = amount.abs();
    let mut bands: Vec<Region2D> = Vec::new();
    let all_loops: Vec<&Vec<[f64; 2]>> = std::iter::once(&outer_verts)
        .chain(hole_verts.iter())
        .collect();
    for ring in all_loops {
        build_boundary_bands(ring, d, mode, segments, &mut bands)?;
    }
    let band_union = union_regions(bands, segments)?;
    let op = if amount > 0.0 {
        BoolOp2D::Union
    } else {
        BoolOp2D::Difference
    };
    let result = boolean_regions(std::slice::from_ref(reg), &band_union, op, segments)?;
    Some(result)
}

/// Offsets a single directed vertex ring to the **right** of each directed edge
/// by `mode.amount()` (expanding a CCW outer ring or shrinking a CW hole ring).
fn offset_ring(verts: &[[f64; 2]], mode: OffsetMode, segments: usize) -> Option<Vec<[f64; 2]>> {
    let len = verts.len();
    if len < 3 {
        return None;
    }
    let dist = mode.amount();
    let mut normals = Vec::with_capacity(len);
    for idx in 0..len {
        let nxt = next_wrap(idx, len)?;
        let dx = verts[nxt][0] - verts[idx][0];
        let dy = verts[nxt][1] - verts[idx][1];
        let edge_len = dx.hypot(dy);
        if !edge_len.is_finite() || edge_len <= GEOM_TOL {
            return None;
        }
        // Right-hand unit normal for directed edge a -> b.
        normals.push([dy / edge_len, -dx / edge_len]);
    }

    let arc_segs = segments.clamp(8, MAX_OFFSET_ARC_SEGMENTS);
    let mut out = Vec::with_capacity(len);
    for idx in 0..len {
        let prev = if idx == 0 {
            len.checked_sub(1)?
        } else {
            idx.checked_sub(1)?
        };
        let vert = verts[idx];
        let n0 = normals[prev];
        let n1 = normals[idx];
        let p0 = [vert[0] + n0[0] * dist, vert[1] + n0[1] * dist];
        let p1 = [vert[0] + n1[0] * dist, vert[1] + n1[1] * dist];

        let cross = n0[0] * n1[1] - n0[1] * n1[0];
        let dot = n0[0] * n1[0] + n0[1] * n1[1];
        // A corner is "outer" (expands into a fan/chamfer) when the offset shifts
        // the two adjacent edges apart.
        let is_outer_corner = cross * dist > 0.0;

        if (1.0 - dot).abs() <= COLLINEAR_TOL {
            out.push(p0);
            continue;
        }

        match mode {
            OffsetMode::Round(_) if is_outer_corner => {
                let a0 = n0[1].atan2(n0[0]);
                let mut sweep = cross.atan2(dot);
                if dist < 0.0 && sweep > 0.0 {
                    sweep -= std::f64::consts::TAU;
                } else if dist > 0.0 && sweep < 0.0 {
                    sweep += std::f64::consts::TAU;
                }
                let steps = ((sweep.abs() / std::f64::consts::TAU)
                    * f64::from(u32::try_from(arc_segs).ok()?))
                .ceil()
                .clamp(2.0, f64::from(u32::try_from(MAX_OFFSET_ARC_SEGMENTS).ok()?));
                let steps_u = format!("{steps:.0}").parse::<usize>().ok()?;
                let radius = dist.abs();
                for step_idx in 0..=steps_u {
                    let frac = f64::from(u32::try_from(step_idx).ok()?)
                        / f64::from(u32::try_from(steps_u).ok()?);
                    let ang = a0 + sweep * frac;
                    let (sin_a, cos_a) = ang.sin_cos();
                    out.push([vert[0] + radius * cos_a, vert[1] + radius * sin_a]);
                }
            }
            OffsetMode::Delta { chamfer: true, .. } if is_outer_corner => {
                out.push(p0);
                out.push(p1);
            }
            _ => {
                // Miter line-line intersection of offset edges.
                let dir0 = [-n0[1], n0[0]];
                let dir1 = [-n1[1], n1[0]];
                if let Some(hit) = intersect_infinite_lines(p0, dir0, p1, dir1) {
                    // Guard against near-parallel spikes on razor-sharp corners.
                    let miter_len = dist_sq(hit, vert).sqrt();
                    if miter_len.is_finite() && miter_len <= dist.abs() * 10.0 + MITER_SAFETY_EPS {
                        out.push(hit);
                    } else {
                        out.push(p0);
                        out.push(p1);
                    }
                } else {
                    out.push(p0);
                }
            }
        }
    }
    let cleaned = simplify_ring(&out, COLLINEAR_TOL);
    if cleaned.len() < 3 {
        None
    } else {
        Some(cleaned)
    }
}

fn build_boundary_bands(
    ring: &[[f64; 2]],
    radius: f64,
    mode: OffsetMode,
    segments: usize,
    out: &mut Vec<Region2D>,
) -> Option<()> {
    let n = ring.len();
    for i in 0..n {
        let j = next_wrap(i, n)?;
        let a = ring[i];
        let b = ring[j];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= GEOM_TOL {
            continue;
        }
        let nx = -dy / len * radius;
        let ny = dx / len * radius;
        let quad = vec![
            [a[0] + nx, a[1] + ny],
            [a[0] - nx, a[1] - ny],
            [b[0] - nx, b[1] - ny],
            [b[0] + nx, b[1] + ny],
        ];
        let mut lp = Loop2D::Polygon { vertices: quad };
        lp.ensure_ccw();
        out.push(Region2D {
            outer: lp,
            holes: Vec::new(),
        });
        match mode {
            OffsetMode::Round(_) => {
                let cap_segs = segments.clamp(8, MAX_OFFSET_ARC_SEGMENTS);
                let circ = Loop2D::Circle { center: a, radius };
                let verts = circ.to_ccw_vertices(cap_segs)?;
                out.push(Region2D {
                    outer: Loop2D::Polygon { vertices: verts },
                    holes: Vec::new(),
                });
            }
            OffsetMode::Delta { .. } => {
                let sq = vec![
                    [a[0] - radius, a[1] - radius],
                    [a[0] + radius, a[1] - radius],
                    [a[0] + radius, a[1] + radius],
                    [a[0] - radius, a[1] + radius],
                ];
                out.push(Region2D {
                    outer: Loop2D::Polygon { vertices: sq },
                    holes: Vec::new(),
                });
            }
        }
    }
    Some(())
}

fn intersect_infinite_lines(
    p0: [f64; 2],
    d0: [f64; 2],
    p1: [f64; 2],
    d1: [f64; 2],
) -> Option<[f64; 2]> {
    let denom = d0[0] * d1[1] - d0[1] * d1[0];
    if denom.abs() <= GEOM_TOL {
        return None;
    }
    let rx = p1[0] - p0[0];
    let ry = p1[1] - p0[1];
    let t = (rx * d1[1] - ry * d1[0]) / denom;
    let x = p0[0] + t * d0[0];
    let y = p0[1] + t * d0[1];
    (x.is_finite() && y.is_finite()).then_some([x, y])
}

fn ring_self_intersects(verts: &[[f64; 2]]) -> bool {
    let n = verts.len();
    if n < 4 {
        return false;
    }
    for i in 0..n {
        let Some(ni) = next_wrap(i, n) else {
            return true;
        };
        for j in 0..n {
            if j <= i {
                continue;
            }
            let Some(nj) = next_wrap(j, n) else {
                return true;
            };
            if ni == j || nj == i {
                continue;
            }
            if crate::sketch::segments_intersect(verts[i], verts[ni], verts[j], verts[nj]) {
                return true;
            }
        }
    }
    false
}

type EdgeKey = ((i64, i64), (i64, i64));
type EdgeMap = BTreeMap<EdgeKey, ([f64; 2], [f64; 2])>;

/// Planar-arrangement overlay boolean engine for arbitrary simple/concave/holed
/// 2D polygons with full support for collinear and coincident edges.
fn arrangement_boolean(
    lhs: &[Region2D],
    rhs: &[Region2D],
    op: BoolOp2D,
    segments: usize,
) -> Option<Vec<Region2D>> {
    let mut raw_segs: Vec<([f64; 2], [f64; 2])> = Vec::new();
    for reg in lhs.iter().chain(rhs.iter()) {
        for lp in std::iter::once(&reg.outer).chain(reg.holes.iter()) {
            let verts = lp.to_ccw_vertices(segments)?;
            for i in 0..verts.len() {
                let ni = next_wrap(i, verts.len())?;
                if dist_sq(verts[i], verts[ni]) > GEOM_TOL * GEOM_TOL {
                    if raw_segs.len() >= MAX_BOOL2D_SEGMENTS {
                        return None;
                    }
                    raw_segs.push((verts[i], verts[ni]));
                }
            }
        }
    }
    if raw_segs.is_empty() {
        return Some(Vec::new());
    }

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(pt_a, pt_b) in &raw_segs {
        min_x = min_x.min(pt_a[0]).min(pt_b[0]);
        min_y = min_y.min(pt_a[1]).min(pt_b[1]);
        max_x = max_x.max(pt_a[0]).max(pt_b[0]);
        max_y = max_y.max(pt_a[1]).max(pt_b[1]);
    }
    let diag = (max_x - min_x).hypot(max_y - min_y).max(1.0);
    let snap_tol = (diag * SNAP_SCALE_FACTOR).max(MIN_SNAP_TOL);
    let snap_inv = 1.0 / snap_tol;

    // Collect split parameters per segment from all pairwise intersections and
    // touching endpoints.
    let seg_count = raw_segs.len();
    let mut splits: Vec<Vec<f64>> = (0..seg_count).map(|_| vec![0.0, 1.0]).collect();
    for i in 0..seg_count {
        let (a0, a1) = raw_segs[i];
        let start_j = i.checked_add(1)?;
        for j in start_j..seg_count {
            let (b0, b1) = raw_segs[j];
            if let Some((ta, tb)) = segment_proper_intersection_params(a0, a1, b0, b1, snap_tol) {
                if ta > PARAM_TOL && ta < 1.0 - PARAM_TOL {
                    splits[i].push(ta);
                }
                if tb > PARAM_TOL && tb < 1.0 - PARAM_TOL {
                    splits[j].push(tb);
                }
            } else {
                // Handle collinear overlap / endpoint-on-segment touches.
                for pt in [b0, b1] {
                    if let Some(t) = point_on_segment_param(pt, a0, a1, snap_tol) {
                        splits[i].push(t);
                    }
                }
                for pt in [a0, a1] {
                    if let Some(t) = point_on_segment_param(pt, b0, b1, snap_tol) {
                        splits[j].push(t);
                    }
                }
            }
        }
    }

    // Deduplicate undirected atomic segments using quantized snap keys.
    let snap_key = |pt: [f64; 2]| -> (i64, i64) {
        let kx = format!("{:.0}", (pt[0] * snap_inv).round())
            .parse::<i64>()
            .unwrap_or(0);
        let ky = format!("{:.0}", (pt[1] * snap_inv).round())
            .parse::<i64>()
            .unwrap_or(0);
        (kx, ky)
    };
    let mut seen_edges: EdgeMap = BTreeMap::new();
    for i in 0..seg_count {
        let (p0, p1) = raw_segs[i];
        let ts = &mut splits[i];
        ts.sort_by(f64::total_cmp);
        ts.dedup_by(|x, y| (*x - *y).abs() <= PARAM_TOL);
        for pair in ts.windows(2) {
            let seg_start = lerp2(p0, p1, pair[0]);
            let seg_end = lerp2(p0, p1, pair[1]);
            if dist_sq(seg_start, seg_end) <= snap_tol * snap_tol {
                continue;
            }
            let ks = snap_key(seg_start);
            let ke = snap_key(seg_end);
            if ks == ke {
                continue;
            }
            let key = if ks < ke { (ks, ke) } else { (ke, ks) };
            if !seen_edges.contains_key(&key) {
                if seen_edges.len() >= MAX_BOOL2D_EDGES {
                    return None;
                }
                seen_edges.insert(key, (seg_start, seg_end));
            }
        }
    }

    // Classify each atomic segment's left/right sides and emit oriented boundary
    // edges with the boolean interior strictly on the LEFT.
    let mut directed: Vec<([f64; 2], [f64; 2])> = Vec::new();
    let mut outgoing: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (pt_a, pt_b) in seen_edges.into_values() {
        let dx = pt_b[0] - pt_a[0];
        let dy = pt_b[1] - pt_a[1];
        let len = dx.hypot(dy);
        if !len.is_finite() || len <= snap_tol {
            continue;
        }
        let mid = [(pt_a[0] + pt_b[0]) * 0.5, (pt_a[1] + pt_b[1]) * 0.5];
        let probe = (len * 0.1)
            .min(diag * PROBE_SCALE_FACTOR)
            .max(snap_tol * 2.0);
        let nx = -dy / len * probe;
        let ny = dx / len * probe;
        let left_pt = [mid[0] + nx, mid[1] + ny];
        let right_pt = [mid[0] - nx, mid[1] - ny];
        let in_left = op.eval(
            point_in_regions(left_pt, lhs),
            point_in_regions(left_pt, rhs),
        );
        let in_right = op.eval(
            point_in_regions(right_pt, lhs),
            point_in_regions(right_pt, rhs),
        );
        if in_left == in_right {
            continue;
        }
        let (start, end) = if in_left { (pt_a, pt_b) } else { (pt_b, pt_a) };
        let idx = directed.len();
        directed.push((start, end));
        outgoing.entry(snap_key(start)).or_default().push(idx);
    }

    if directed.is_empty() {
        return Some(Vec::new());
    }

    // Trace directed edges into simple closed loops. At branch vertices pick the
    // sharpest RIGHT turn (minimizing enclosed region angle without crossing).
    let mut used = vec![false; directed.len()];
    let mut loops: Vec<Loop2D> = Vec::new();
    for start_idx in 0..directed.len() {
        if used[start_idx] {
            continue;
        }
        let mut ring: Vec<[f64; 2]> = Vec::new();
        let mut cur_idx = start_idx;
        let start_key = snap_key(directed[start_idx].0);
        let mut closed = false;
        for _ in 0..=directed.len() {
            if used[cur_idx] {
                break;
            }
            used[cur_idx] = true;
            let (pt_a, pt_b) = directed[cur_idx];
            ring.push(pt_a);
            let qk = snap_key(pt_b);
            if qk == start_key {
                closed = true;
                break;
            }
            let Some(cands) = outgoing.get(&qk) else {
                break;
            };
            let in_dir = [pt_b[0] - pt_a[0], pt_b[1] - pt_a[1]];
            let in_ang = in_dir[1].atan2(in_dir[0]);
            let mut best: Option<(usize, f64)> = None;
            for &cand_idx in cands {
                if used[cand_idx] {
                    continue;
                }
                let (cp, cq) = directed[cand_idx];
                let out_ang = (cq[1] - cp[1]).atan2(cq[0] - cp[0]);
                // Turn angle measured CCW from reverse incoming direction `in_ang + PI`.
                let mut rel = (in_ang + std::f64::consts::PI) - out_ang;
                while rel <= 0.0 {
                    rel += std::f64::consts::TAU;
                }
                while rel > std::f64::consts::TAU {
                    rel -= std::f64::consts::TAU;
                }
                // Smallest positive angle measured CW from incoming back-vector
                // hugs the interior on the left.
                if best.is_none_or(|(_, best_ang)| rel < best_ang) {
                    best = Some((cand_idx, rel));
                }
            }
            let Some((next_idx, _)) = best else {
                break;
            };
            cur_idx = next_idx;
        }
        if closed && ring.len() >= 3 {
            let simplified = simplify_ring(&ring, snap_tol.max(COLLINEAR_TOL));
            if simplified.len() >= 3 && signed_area(&simplified).abs() > GEOM_TOL {
                if loops.len() >= MAX_SKETCH_LOOPS {
                    return None;
                }
                loops.push(Loop2D::Polygon {
                    vertices: simplified,
                });
            }
        }
    }

    classify_loops_into_regions(&loops)
}

fn classify_loops_into_regions(loops: &[Loop2D]) -> Option<Vec<Region2D>> {
    if loops.is_empty() {
        return Some(Vec::new());
    }
    let areas: Vec<f64> = loops.iter().map(Loop2D::abs_area).collect();
    let mut depths = vec![0usize; loops.len()];
    let mut parents: Vec<Option<usize>> = vec![None; loops.len()];

    for (i, inner) in loops.iter().enumerate() {
        let probe = inner.sample_point();
        let mut best_parent: Option<(usize, f64)> = None;
        for (j, outer) in loops.iter().enumerate() {
            if i == j {
                continue;
            }
            if areas[j] > areas[i] + GEOM_TOL && outer.contains_point(probe) {
                depths[i] = depths[i].checked_add(1)?;
                if best_parent.is_none_or(|(_, best_a)| areas[j] < best_a) {
                    best_parent = Some((j, areas[j]));
                }
            }
        }
        parents[i] = best_parent.map(|(idx, _)| idx);
    }

    let mut reg_for_loop: Vec<Option<usize>> = vec![None; loops.len()];
    let mut regions: Vec<Region2D> = Vec::new();
    for (i, lp) in loops.iter().enumerate() {
        if depths[i] & 1 == 0 {
            let mut outer = lp.clone();
            outer.ensure_ccw();
            reg_for_loop[i] = Some(regions.len());
            regions.push(Region2D {
                outer,
                holes: Vec::new(),
            });
        }
    }
    for (i, lp) in loops.iter().enumerate() {
        if depths[i] & 1 == 1 {
            let p_idx = parents[i]?;
            let r_idx = reg_for_loop[p_idx]?;
            let mut hole = lp.clone();
            hole.ensure_cw();
            regions[r_idx].holes.push(hole);
        }
    }
    Some(regions)
}

fn lerp2(a: [f64; 2], b: [f64; 2], t: f64) -> [f64; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

fn segment_proper_intersection_params(
    a0: [f64; 2],
    a1: [f64; 2],
    b0: [f64; 2],
    b1: [f64; 2],
    tol: f64,
) -> Option<(f64, f64)> {
    let dax = a1[0] - a0[0];
    let day = a1[1] - a0[1];
    let dbx = b1[0] - b0[0];
    let dby = b1[1] - b0[1];
    let denom = dax * dby - day * dbx;
    if denom.abs() <= tol * tol {
        return None;
    }
    let rx = b0[0] - a0[0];
    let ry = b0[1] - a0[1];
    let ta = (rx * dby - ry * dbx) / denom;
    let tb = (rx * day - ry * dax) / denom;
    if (-PARAM_MARGIN..=1.0 + PARAM_MARGIN).contains(&ta)
        && (-PARAM_MARGIN..=1.0 + PARAM_MARGIN).contains(&tb)
    {
        Some((ta.clamp(0.0, 1.0), tb.clamp(0.0, 1.0)))
    } else {
        None
    }
}

fn point_on_segment_param(p: [f64; 2], a: [f64; 2], b: [f64; 2], tol: f64) -> Option<f64> {
    if point_segment_dist_sq(p, a, b) > tol * tol {
        return None;
    }
    let abx = b[0] - a[0];
    let aby = b[1] - a[1];
    let len_sq = abx * abx + aby * aby;
    if len_sq <= GEOM_TOL {
        return None;
    }
    let t = ((p[0] - a[0]) * abx + (p[1] - a[1]) * aby) / len_sq;
    (t > PARAM_TOL && t < 1.0 - PARAM_TOL).then_some(t)
}

fn simplify_ring(ring: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let mut pts: Vec<[f64; 2]> = Vec::with_capacity(ring.len());
    for &p in ring {
        if pts
            .last()
            .is_some_and(|prev| dist_sq(*prev, p) <= tol * tol)
        {
            continue;
        }
        pts.push(p);
    }
    while pts.len() >= 2 {
        let Some(last) = pts.len().checked_sub(1) else {
            break;
        };
        if dist_sq(pts[0], pts[last]) <= tol * tol {
            pts.pop();
        } else {
            break;
        }
    }
    // Remove strictly collinear intermediate vertices.
    let mut changed = true;
    while changed && pts.len() >= 3 {
        changed = false;
        let mut next = Vec::with_capacity(pts.len());
        let n = pts.len();
        for i in 0..n {
            let Some(prev_idx) = (if i == 0 {
                n.checked_sub(1)
            } else {
                i.checked_sub(1)
            }) else {
                return pts;
            };
            let prev = pts[prev_idx];
            let cur = pts[i];
            let nxt = pts[next_wrap(i, n).unwrap_or(0)];
            let d = point_segment_dist_sq(cur, prev, nxt).sqrt();
            let area2 = orient(prev, cur, nxt).abs();
            let base = dist_sq(prev, nxt).sqrt();
            if base > tol && area2 <= tol * base && d <= tol {
                changed = true;
                continue;
            }
            next.push(cur);
        }
        pts = next;
    }
    pts
}
