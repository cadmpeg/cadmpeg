// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `TrimNurbsSurface`, `Boundary`, and 2D UV `NurbsCurve` trimming
//! loop parsing and CADIR sheet `Body` lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::ast::FbxNode;
use crate::loss::FbxLossCode;
use crate::nurbs::{
    apply_affine, eval_clamped_bspline_homogeneous, eval_nurbs_surface_point, FbxNurbsGeometry,
    NurbsEmitEnv, UNIT_WEIGHT_EPS,
};

/// Maximum number of `Boundary` loops admitted on a single `TrimNurbsSurface`.
// resource-cap: MAX_TRIM_LOOPS = 2
const MAX_TRIM_LOOPS: usize = 4_096;

/// Maximum number of UV curve segments admitted in a single `Boundary` loop.
// resource-cap: MAX_TRIM_CURVES_PER_LOOP = 2
const MAX_TRIM_CURVES_PER_LOOP: usize = 8_192;

/// Tolerance for snapping tiny floating-point noise on UV boundary loops.
const UV_DOMAIN_SNAP_EPS: f64 = 1e-6;

/// Tolerance for closing consecutive UV trimming segments into a loop.
const UV_LOOP_CLOSE_EPS: f64 = 1e-4;

/// Number of samples evaluated along curved UV trim segments to fit 3D edge curves.
const TRIM_CURVE_SAMPLES: usize = 17;

/// Minimum non-degenerate UV area required for a closed trimming loop.
const MIN_TRIM_LOOP_AREA: f64 = 1e-12;

/// Minimum pivot magnitude accepted when solving the cubic B-spline interpolation system.
const PIVOT_ZERO_EPS: f64 = 1e-12;

/// Parsed FBX `TrimNurbsSurface` header node.
#[derive(Debug, Clone)]
pub(crate) struct FbxTrimNurbsSurface {
    pub(crate) fbx_id: i64,
    pub(crate) name: String,
    pub(crate) flip_normals: bool,
}

/// Parsed FBX `Boundary` header node.
#[derive(Debug, Clone)]
pub(crate) struct FbxTrimBoundary {
    pub(crate) fbx_id: i64,
}

/// A parsed trimming curve normalized into a clamped UV curve segment.
#[derive(Debug, Clone)]
struct UvSegment {
    order: usize,
    knots: Vec<f64>,
    /// Un-multiplied `(u, v, 0.0, w)` control points.
    points: Vec<[f64; 4]>,
    t0: f64,
    t1: f64,
    start_uv: [f64; 2],
    end_uv: [f64; 2],
}

impl UvSegment {
    fn from_curve(geom: &FbxNurbsGeometry, domain_u: [f64; 2], domain_v: [f64; 2]) -> Option<Self> {
        let FbxNurbsGeometry::Curve {
            order,
            knots,
            points,
            ..
        } = geom
        else {
            return None;
        };
        let order = *order;
        let degree = order.checked_sub(1)?;
        if points.len() < order || knots.len() != points.len().checked_add(order)? {
            return None;
        }
        let t0 = knots[degree];
        let t1 = knots[points.len()];
        if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
            return None;
        }

        // Verify and snap UV control points within the surface parameter domain.
        let mut uv_pts = Vec::with_capacity(points.len());
        for &[u, v, _z, w] in points {
            if !u.is_finite() || !v.is_finite() || !w.is_finite() || w <= 0.0 {
                return None;
            }
            if u < domain_u[0] - UV_DOMAIN_SNAP_EPS
                || u > domain_u[1] + UV_DOMAIN_SNAP_EPS
                || v < domain_v[0] - UV_DOMAIN_SNAP_EPS
                || v > domain_v[1] + UV_DOMAIN_SNAP_EPS
            {
                return None;
            }
            let su = u.clamp(domain_u[0], domain_u[1]);
            let sv = v.clamp(domain_v[0], domain_v[1]);
            uv_pts.push([su, sv, 0.0, w]);
        }

        let start = eval_clamped_bspline_homogeneous(knots, &uv_pts, order, t0)?;
        let end = eval_clamped_bspline_homogeneous(knots, &uv_pts, order, t1)?;
        Some(Self {
            order,
            knots: knots.clone(),
            points: uv_pts,
            t0,
            t1,
            start_uv: [start[0], start[1]],
            end_uv: [end[0], end[1]],
        })
    }

    fn reversed(&self) -> Option<Self> {
        let sum = self.t0 + self.t1;
        let mut knots = self.knots.clone();
        knots.reverse();
        for k in &mut knots {
            *k = sum - *k;
            if !k.is_finite() {
                return None;
            }
        }
        let mut points = self.points.clone();
        points.reverse();
        Some(Self {
            order: self.order,
            knots,
            points,
            t0: self.t0,
            t1: self.t1,
            start_uv: self.end_uv,
            end_uv: self.start_uv,
        })
    }

    fn eval_uv(&self, t: f64) -> Option<[f64; 2]> {
        let pt = eval_clamped_bspline_homogeneous(&self.knots, &self.points, self.order, t)?;
        Some([pt[0], pt[1]])
    }
}

/// Parses a `Geometry` node of subtype `TrimNurbsSurface`.
pub(crate) fn parse_trim_nurbs_surface(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
) -> FbxTrimNurbsSurface {
    let flip_normals = node
        .child("FlipNormals")
        .and_then(|n| n.properties.first())
        .and_then(|p| p.as_bool().or_else(|| p.as_i64().map(|v| v != 0)))
        .unwrap_or(false);
    FbxTrimNurbsSurface {
        fbx_id,
        name,
        flip_normals,
    }
}

/// Parses a `Geometry` node of subtype `Boundary`.
pub(crate) fn parse_trim_boundary(fbx_id: i64) -> FbxTrimBoundary {
    FbxTrimBoundary { fbx_id }
}

/// Plans which standalone `NurbsSurface` and `NurbsCurve` objects are consumed
/// by valid `TrimNurbsSurface` assemblies.
pub(crate) struct TrimResolution {
    pub(crate) consumed_nurbs_ids: BTreeSet<i64>,
    pub(crate) resolved: Vec<ResolvedTrimSurface>,
    pub(crate) failed_count: usize,
}

pub(crate) struct ResolvedTrimSurface {
    pub(crate) trim: FbxTrimNurbsSurface,
    pub(crate) surface_idx: usize,
    outer_loop: Vec<UvSegment>,
    inner_loops: Vec<Vec<UvSegment>>,
}

/// Resolves all `TrimNurbsSurface` nodes against parsed `NurbsSurface`,
/// `Boundary`, and `NurbsCurve` nodes using `OO` connections.
pub(crate) fn resolve_trim_surfaces(
    trims: &[FbxTrimNurbsSurface],
    boundaries: &[FbxTrimBoundary],
    nurbs: &[FbxNurbsGeometry],
    oo_connections: &[(i64, i64)],
    losses: &mut Vec<LossNote>,
) -> TrimResolution {
    let mut consumed_nurbs_ids = BTreeSet::new();
    let mut resolved = Vec::new();
    let mut failed_count = 0_usize;

    if trims.is_empty() {
        return TrimResolution {
            consumed_nurbs_ids,
            resolved,
            failed_count,
        };
    }

    let boundary_ids: BTreeSet<i64> = boundaries.iter().map(|b| b.fbx_id).collect();
    let mut nurbs_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, item) in nurbs.iter().enumerate() {
        nurbs_by_id.entry(item.fbx_id()).or_insert(idx);
    }

    // Collect children connected via OO to each parent ID.
    let mut children_of: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for &(child, parent) in oo_connections {
        children_of.entry(parent).or_default().push(child);
    }

    // Track consumed boundaries so orphaned boundaries can still be reported.
    let mut used_boundaries: BTreeSet<i64> = BTreeSet::new();

    for trim in trims {
        let children = children_of
            .get(&trim.fbx_id)
            .map_or([].as_slice(), Vec::as_slice);

        let mut surf_idx_opt: Option<usize> = None;
        let mut loop_boundary_ids: Vec<i64> = Vec::new();
        for &cid in children {
            if let Some(&n_idx) = nurbs_by_id.get(&cid) {
                if matches!(nurbs[n_idx], FbxNurbsGeometry::Surface { .. }) {
                    if surf_idx_opt.is_none() {
                        surf_idx_opt = Some(n_idx);
                    }
                    continue;
                }
            }
            if boundary_ids.contains(&cid) {
                loop_boundary_ids.push(cid);
            }
        }

        let Some(surf_idx) = surf_idx_opt else {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) has no connected NurbsSurface",
                trim.name, trim.fbx_id
            )));
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        };

        let FbxNurbsGeometry::Surface {
            order_u,
            order_v,
            knots_u,
            knots_v,
            ..
        } = &nurbs[surf_idx]
        else {
            continue;
        };
        let (Some(deg_u), Some(deg_v)) = (order_u.checked_sub(1), order_v.checked_sub(1)) else {
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        };
        let (Some(nu), Some(nv)) = (
            knots_u.len().checked_sub(*order_u),
            knots_v.len().checked_sub(*order_v),
        ) else {
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        };
        let domain_u = [knots_u[deg_u], knots_u[nu]];
        let domain_v = [knots_v[deg_v], knots_v[nv]];

        if loop_boundary_ids.is_empty() || loop_boundary_ids.len() > MAX_TRIM_LOOPS {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) has invalid boundary loop count {}",
                trim.name,
                trim.fbx_id,
                loop_boundary_ids.len()
            )));
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        }

        let mut built_loops: Vec<(f64, Vec<UvSegment>)> = Vec::new();
        let mut loop_curve_ids: Vec<i64> = Vec::new();
        let mut trim_ok = true;

        for &bid in &loop_boundary_ids {
            used_boundaries.insert(bid);
            let b_children = children_of.get(&bid).map_or([].as_slice(), Vec::as_slice);
            let mut segs = Vec::new();
            for &cid in b_children {
                let Some(&n_idx) = nurbs_by_id.get(&cid) else {
                    trim_ok = false;
                    break;
                };
                if !matches!(nurbs[n_idx], FbxNurbsGeometry::Curve { .. }) {
                    trim_ok = false;
                    break;
                }
                if segs.len() >= MAX_TRIM_CURVES_PER_LOOP {
                    trim_ok = false;
                    break;
                }
                let Some(seg) = UvSegment::from_curve(&nurbs[n_idx], domain_u, domain_v) else {
                    trim_ok = false;
                    break;
                };
                segs.push(seg);
                loop_curve_ids.push(cid);
            }
            if !trim_ok || segs.is_empty() {
                trim_ok = false;
                break;
            }
            let Some(chained) = chain_closed_loop(segs) else {
                trim_ok = false;
                break;
            };
            let signed_area = loop_signed_uv_area(&chained);
            if !(signed_area.is_finite() && signed_area.abs() > MIN_TRIM_LOOP_AREA) {
                trim_ok = false;
                break;
            }
            built_loops.push((signed_area, chained));
        }

        if !trim_ok || built_loops.is_empty() {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) has disconnected, out-of-domain, or degenerate boundary loop(s)",
                trim.name, trim.fbx_id
            )));
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        }

        // Largest absolute UV area is the outer boundary; remaining loops are inner holes.
        // Orient loops to agree with both each other and `face.sense` (`FlipNormals`):
        // - `Sense::Forward`: outer CCW (`+`), inner CW (`-`)
        // - `Sense::Reversed`: outer CW (`-`), inner CCW (`+`)
        let outer_ccw = !trim.flip_normals;
        let mut outer_pos = 0_usize;
        let mut best_abs_area = built_loops[0].0.abs();
        for (i, (area, _)) in built_loops.iter().enumerate().skip(1) {
            if area.abs() > best_abs_area {
                best_abs_area = area.abs();
                outer_pos = i;
            }
        }
        let (outer_area, outer_raw) = built_loops.swap_remove(outer_pos);
        let Some(outer_loop) = orient_loop(outer_raw, outer_area, outer_ccw) else {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) failed to orient outer loop",
                trim.name, trim.fbx_id
            )));
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        };
        let mut inner_loops = Vec::with_capacity(built_loops.len());
        let mut inner_ok = true;
        for (inner_area, inner_raw) in built_loops {
            let Some(oriented) = orient_loop(inner_raw, inner_area, !outer_ccw) else {
                inner_ok = false;
                break;
            };
            inner_loops.push(oriented);
        }
        if !inner_ok {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) failed to orient inner hole loop",
                trim.name, trim.fbx_id
            )));
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
            continue;
        }

        consumed_nurbs_ids.insert(nurbs[surf_idx].fbx_id());
        for cid in loop_curve_ids {
            consumed_nurbs_ids.insert(cid);
        }
        resolved.push(ResolvedTrimSurface {
            trim: trim.clone(),
            surface_idx: surf_idx,
            outer_loop,
            inner_loops,
        });
    }

    // Any standalone Boundary node not referenced by a TrimNurbsSurface is unlowered.
    for b in boundaries {
        if !used_boundaries.contains(&b.fbx_id) {
            if let Some(next) = failed_count.checked_add(1) {
                failed_count = next;
            }
        }
    }

    TrimResolution {
        consumed_nurbs_ids,
        resolved,
        failed_count,
    }
}

fn uv_dist(a: [f64; 2], b: [f64; 2]) -> f64 {
    let du = a[0] - b[0];
    let dv = a[1] - b[1];
    (du * du + dv * dv).sqrt()
}

/// Orders segments into a closed UV loop, reversing segments when needed.
fn chain_closed_loop(segments: Vec<UvSegment>) -> Option<Vec<UvSegment>> {
    if segments.is_empty() {
        return None;
    }
    if segments.len() == 1 {
        let s = &segments[0];
        return (uv_dist(s.start_uv, s.end_uv) <= UV_LOOP_CLOSE_EPS).then_some(segments);
    }

    let mut remaining = segments;
    let first = remaining.remove(0);
    let mut chain = vec![first];

    while !remaining.is_empty() {
        let tail = chain.last()?.end_uv;
        let mut found: Option<(usize, bool)> = None;
        let mut best_d = UV_LOOP_CLOSE_EPS;
        for (i, cand) in remaining.iter().enumerate() {
            let d_fwd = uv_dist(tail, cand.start_uv);
            if d_fwd <= best_d {
                best_d = d_fwd;
                found = Some((i, false));
            }
            let d_rev = uv_dist(tail, cand.end_uv);
            if d_rev < best_d {
                best_d = d_rev;
                found = Some((i, true));
            }
        }
        let (idx, reverse) = found?;
        let next = remaining.remove(idx);
        let oriented = if reverse { next.reversed()? } else { next };
        chain.push(oriented);
    }

    let start = chain.first()?.start_uv;
    let end = chain.last()?.end_uv;
    (uv_dist(start, end) <= UV_LOOP_CLOSE_EPS).then_some(chain)
}

fn loop_signed_uv_area(loop_segs: &[UvSegment]) -> f64 {
    let mut pts: Vec<[f64; 2]> = Vec::new();
    for seg in loop_segs {
        let steps = if seg.order <= 2 && seg.points.len() == 2 {
            1_usize
        } else {
            8_usize
        };
        for i in 0..steps {
            let (Ok(i_u32), Ok(steps_u32)) = (u32::try_from(i), u32::try_from(steps)) else {
                continue;
            };
            let frac = f64::from(i_u32) / f64::from(steps_u32);
            let t = seg.t0 + (seg.t1 - seg.t0) * frac;
            if let Some(uv) = seg.eval_uv(t) {
                pts.push(uv);
            }
        }
    }
    if pts.len() < 3 {
        return 0.0;
    }
    let mut twice_area = 0.0_f64;
    for i in 0..pts.len() {
        let next = i.checked_add(1).filter(|&n| n < pts.len()).unwrap_or(0);
        twice_area += pts[i][0] * pts[next][1] - pts[next][0] * pts[i][1];
    }
    0.5 * twice_area
}

fn orient_loop(
    mut loop_segs: Vec<UvSegment>,
    signed_area: f64,
    want_ccw: bool,
) -> Option<Vec<UvSegment>> {
    let is_ccw = signed_area > 0.0;
    if is_ccw == want_ccw {
        return Some(loop_segs);
    }
    loop_segs.reverse();
    let mut out = Vec::with_capacity(loop_segs.len());
    for seg in loop_segs {
        out.push(seg.reversed()?);
    }
    Some(out)
}

struct TrimSurfaceRef<'a> {
    order_u: usize,
    order_v: usize,
    knots_u: &'a [f64],
    knots_v: &'a [f64],
    pts_mm: &'a [[f64; 4]],
}

/// Fits a clamped 3D NURBS curve passing exactly through `start_pt` and `end_pt`
/// along the surface image `S(seg(t))` over `[seg.t0, seg.t1]`.
fn build_3d_edge_curve(
    seg: &UvSegment,
    surf: &TrimSurfaceRef<'_>,
    start_pt: [f64; 3],
    end_pt: [f64; 3],
) -> Option<NurbsCurve> {
    let is_linear_uv = seg.order == 2 && seg.points.len() == 2;
    let sample_count = if is_linear_uv && surf.order_u == 2 && surf.order_v == 2 {
        2_usize
    } else {
        TRIM_CURVE_SAMPLES
    };
    let last_idx = sample_count.checked_sub(1)?;
    let mut params = Vec::with_capacity(sample_count);
    let mut samples = Vec::with_capacity(sample_count);

    for i in 0..sample_count {
        let i_u32 = u32::try_from(i).ok()?;
        let last_u32 = u32::try_from(last_idx).ok()?;
        let frac = f64::from(i_u32) / f64::from(last_u32);
        let t = if i == 0 {
            seg.t0
        } else if i == last_idx {
            seg.t1
        } else {
            seg.t0 + (seg.t1 - seg.t0) * frac
        };
        params.push(t);
        let pt = if i == 0 {
            start_pt
        } else if i == last_idx {
            end_pt
        } else {
            let uv = seg.eval_uv(t)?;
            eval_nurbs_surface_point(
                surf.order_u,
                surf.order_v,
                surf.knots_u,
                surf.knots_v,
                surf.pts_mm,
                uv[0],
                uv[1],
            )?
        };
        samples.push(Point3::new(pt[0], pt[1], pt[2]));
    }

    // Use a clamped degree-1 polyline when only 2 samples are needed.
    if sample_count == 2 {
        let knots = vec![seg.t0, seg.t0, seg.t1, seg.t1];
        return NurbsCurve::from_lanes(1, knots, samples, None, false).ok();
    }

    // Try exact clamped cubic B-spline interpolation (Piegl & Tiller §9.2.1);
    // fall back to clamped degree-1 polyline if the linear system is ill-conditioned.
    if let Some(cubic) = fit_clamped_cubic_bspline(&params, &samples) {
        return Some(cubic);
    }

    let mut knots = Vec::with_capacity(sample_count.checked_add(2)?);
    knots.push(params[0]);
    knots.extend_from_slice(&params);
    knots.push(params[last_idx]);
    NurbsCurve::from_lanes(1, knots, samples, None, false).ok()
}

fn fit_clamped_cubic_bspline(params: &[f64], samples: &[Point3]) -> Option<NurbsCurve> {
    let n = samples.len();
    if n < 4 || params.len() != n {
        return None;
    }
    let degree = 3_usize;
    let order = 4_usize;
    let knot_len = n.checked_add(order)?;
    let mut knots = Vec::with_capacity(knot_len);
    knots.resize(knot_len, 0.0_f64);
    let t0 = params[0];
    let t1 = params[n.checked_sub(1)?];
    for k in &mut knots[..order] {
        *k = t0;
    }
    for k in &mut knots[n..] {
        *k = t1;
    }
    let interior_count = n.checked_sub(order)?;
    for j in 1..=interior_count {
        let idx = j.checked_add(degree)?;
        knots[idx] = (params[j] + params[j.checked_add(1)?] + params[j.checked_add(2)?]) / 3.0;
    }

    // Build basis matrix A[row][col] = N_{col,3}(params[row]).
    let mut a: Vec<Vec<f64>> = Vec::with_capacity(n);
    for &u in params {
        let basis = eval_basis_row(&knots, n, degree, u)?;
        a.push(basis);
    }
    let mut bx: Vec<f64> = samples.iter().map(|p| p.x).collect();
    let mut by: Vec<f64> = samples.iter().map(|p| p.y).collect();
    let mut bz: Vec<f64> = samples.iter().map(|p| p.z).collect();

    // Gaussian elimination with partial pivoting (n == TRIM_CURVE_SAMPLES == 17).
    for col in 0..n {
        let mut pivot_row = col;
        let mut pivot_val = a[col][col].abs();
        let next_row = col.checked_add(1)?;
        for (r, row) in a.iter().enumerate().take(n).skip(next_row) {
            let v = row[col].abs();
            if v > pivot_val {
                pivot_val = v;
                pivot_row = r;
            }
        }
        if !pivot_val.is_finite() || pivot_val < PIVOT_ZERO_EPS {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            bx.swap(col, pivot_row);
            by.swap(col, pivot_row);
            bz.swap(col, pivot_row);
        }
        let piv = a[col][col];
        let (head, tail) = a.split_at_mut(next_row);
        let piv_row = &head[col];
        for (offset, row) in tail.iter_mut().enumerate() {
            let r = next_row.checked_add(offset)?;
            let factor = row[col] / piv;
            if factor == 0.0 {
                continue;
            }
            for (dst, &src) in row.iter_mut().zip(piv_row.iter()).take(n).skip(col) {
                *dst -= factor * src;
            }
            bx[r] -= factor * bx[col];
            by[r] -= factor * by[col];
            bz[r] -= factor * bz[col];
        }
    }

    let mut cx = Vec::with_capacity(n);
    cx.resize(n, 0.0_f64);
    let mut cy = Vec::with_capacity(n);
    cy.resize(n, 0.0_f64);
    let mut cz = Vec::with_capacity(n);
    cz.resize(n, 0.0_f64);
    for r in (0..n).rev() {
        let mut sx = bx[r];
        let mut sy = by[r];
        let mut sz = bz[r];
        for c in r.checked_add(1)?..n {
            let coeff = a[r][c];
            sx -= coeff * cx[c];
            sy -= coeff * cy[c];
            sz -= coeff * cz[c];
        }
        let diag = a[r][r];
        cx[r] = sx / diag;
        cy[r] = sy / diag;
        cz[r] = sz / diag;
    }

    // Pin exact endpoints to guarantee zero vertex drift.
    let last = n.checked_sub(1)?;
    let mut ctrl = Vec::with_capacity(n);
    for i in 0..n {
        let pt = if i == 0 {
            samples[0]
        } else if i == last {
            samples[last]
        } else {
            Point3::new(cx[i], cy[i], cz[i])
        };
        if !pt.x.is_finite() || !pt.y.is_finite() || !pt.z.is_finite() {
            return None;
        }
        ctrl.push(pt);
    }

    NurbsCurve::from_lanes(3, knots, ctrl, None, false).ok()
}

fn eval_basis_row(knots: &[f64], n: usize, degree: usize, u: f64) -> Option<Vec<f64>> {
    let last = n.checked_sub(1)?;
    let mut row = Vec::with_capacity(n);
    row.resize(n, 0.0_f64);
    if u <= knots[degree] {
        row[0] = 1.0;
        return Some(row);
    }
    if u >= knots[n] {
        row[last] = 1.0;
        return Some(row);
    }
    let mut span = last;
    for s in degree..n {
        if u >= knots[s] && u < knots[s.checked_add(1)?] {
            span = s;
            break;
        }
    }
    let order = degree.checked_add(1)?;
    let mut basis = Vec::with_capacity(order);
    basis.resize(order, 0.0_f64);
    let mut left = Vec::with_capacity(order);
    left.resize(order, 0.0_f64);
    let mut right = Vec::with_capacity(order);
    right.resize(order, 0.0_f64);
    basis[0] = 1.0;
    for j in 1..=degree {
        left[j] = u - knots[span.checked_add(1)?.checked_sub(j)?];
        right[j] = knots[span.checked_add(j)?] - u;
        let mut saved = 0.0_f64;
        for r in 0..j {
            let denom = right[r.checked_add(1)?] + left[j.checked_sub(r)?];
            let temp = if denom.abs() <= 1e-30 {
                0.0
            } else {
                basis[r] / denom
            };
            basis[r] = saved + right[r.checked_add(1)?] * temp;
            saved = left[j.checked_sub(r)?] * temp;
        }
        basis[j] = saved;
    }
    let start = span.checked_sub(degree)?;
    for j in 0..=degree {
        row[start.checked_add(j)?] = basis[j];
    }
    Some(row)
}

/// Lowers one resolved `TrimNurbsSurface` into a trimmed CADIR `BodyKind::Sheet`
/// face with exact classified outer and inner trimming loops.
pub(crate) fn emit_trim_surface_body(
    ctx: &DecodeContext<'_>,
    resolved: &ResolvedTrimSurface,
    base_surface: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FbxNurbsGeometry::Surface {
        order_u,
        order_v,
        knots_u,
        knots_v,
        points,
        ..
    } = base_surface
    else {
        return Ok(());
    };
    let order_u = *order_u;
    let order_v = *order_v;
    let (Some(deg_u_usize), Some(deg_v_usize)) = (order_u.checked_sub(1), order_v.checked_sub(1))
    else {
        return Ok(());
    };
    let (Ok(deg_u), Ok(deg_v)) = (u32::try_from(deg_u_usize), u32::try_from(deg_v_usize)) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX TrimNurbsSurface `{}` (id {}) degree exceeds u32",
            resolved.trim.name, resolved.trim.fbx_id
        )));
        return Ok(());
    };
    let (Some(nu), Some(nv)) = (
        knots_u.len().checked_sub(order_u),
        knots_v.len().checked_sub(order_v),
    ) else {
        return Ok(());
    };

    // Scale and apply model geometric offset to the surface control points in mm.
    let mut pts_mm: Vec<[f64; 4]> = Vec::with_capacity(points.len());
    let mut has_non_unit_weight = false;
    for &[x, y, z, w] in points {
        let scaled = [
            x * env.scale_to_mm,
            y * env.scale_to_mm,
            z * env.scale_to_mm,
        ];
        let [tx, ty, tz] = apply_affine(env.geom_offset_rows, scaled);
        if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() || !w.is_finite() || w <= 0.0 {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) has non-finite control point or non-positive weight",
                resolved.trim.name, resolved.trim.fbx_id
            )));
            return Ok(());
        }
        if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
            has_non_unit_weight = true;
        }
        pts_mm.push([tx, ty, tz, w]);
    }

    let mut grid_pts: Vec<Vec<FinitePoint3>> = Vec::with_capacity(nu);
    let mut grid_weights: Vec<Vec<f64>> = Vec::with_capacity(nu);
    for u in 0..nu {
        let mut col_pts = Vec::with_capacity(nv);
        let mut col_w = Vec::with_capacity(nv);
        for v in 0..nv {
            let Some(flat_idx) = v.checked_mul(nu).and_then(|b| b.checked_add(u)) else {
                return Ok(());
            };
            let [tx, ty, tz, w] = pts_mm[flat_idx];
            let Some(fp) = FinitePoint3::new(Point3::new(tx, ty, tz)) else {
                return Ok(());
            };
            col_pts.push(fp);
            col_w.push(w);
        }
        grid_pts.push(col_pts);
        grid_weights.push(col_w);
    }

    let lanes = NurbsSurfaceLanes::new(grid_pts, has_non_unit_weight.then_some(grid_weights));
    let u_axis = NurbsSurfaceAxis::new(deg_u, knots_u.clone(), false);
    let v_axis = NurbsSurfaceAxis::new(deg_v, knots_v.clone(), false);
    let nurbs_surface = match NurbsSurface::from_lanes(u_axis, v_axis, lanes, false) {
        Ok(s) => s,
        Err(err) => {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) surface rejected: {err}",
                resolved.trim.name, resolved.trim.fbx_id
            )));
            return Ok(());
        }
    };

    let idx = env.nurbs_idx;
    let face_id = FaceId::mint(format!("fbx:geometry:face#trim-{idx}"))
        .map_err(|e| CodecError::malformed(format_args!("fbx trim face id: {e}")))?;

    // Build outer loop and all inner hole loops in a temporary staging buffer so a
    // failure mid-way leaves the IR untouched and records an honest loss.
    let mut staged_points: Vec<Point> = Vec::new();
    let mut staged_vertices: Vec<Vertex> = Vec::new();
    let mut staged_curves: Vec<Curve> = Vec::new();
    let mut staged_edges: Vec<Edge> = Vec::new();
    let mut staged_pcurves: Vec<Pcurve> = Vec::new();
    let mut staged_coedges: Vec<Coedge> = Vec::new();
    let mut staged_loops: Vec<Loop> = Vec::new();

    let all_loops: Vec<&[UvSegment]> = std::iter::once(resolved.outer_loop.as_slice())
        .chain(resolved.inner_loops.iter().map(Vec::as_slice))
        .collect();

    let mut loop_ids: Vec<LoopId> = Vec::with_capacity(all_loops.len());
    let mut edge_counter = 0_usize;

    for (loop_idx, segs) in all_loops.iter().enumerate() {
        let loop_id = LoopId::mint(format!("fbx:geometry:loop#trim-{idx}-{loop_idx}"))
            .map_err(|e| CodecError::malformed(format_args!("fbx trim loop id: {e}")))?;
        let count = segs.len();
        if count == 0 {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) has empty loop",
                resolved.trim.name, resolved.trim.fbx_id
            )));
            return Ok(());
        }

        // One shared corner vertex per segment start point.
        let mut corner_pts: Vec<[f64; 3]> = Vec::with_capacity(count);
        let mut corner_vids: Vec<VertexId> = Vec::with_capacity(count);
        for (v_i, seg) in segs.iter().enumerate() {
            let Some(pos3) = eval_nurbs_surface_point(
                order_u,
                order_v,
                knots_u,
                knots_v,
                &pts_mm,
                seg.start_uv[0],
                seg.start_uv[1],
            ) else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX TrimNurbsSurface `{}` (id {}) failed surface evaluation",
                    resolved.trim.name, resolved.trim.fbx_id
                )));
                return Ok(());
            };
            let Some(fp) = FinitePoint3::new(Point3::new(pos3[0], pos3[1], pos3[2])) else {
                return Ok(());
            };
            let pid = PointId::mint(format!("fbx:geometry:point#trim-{idx}-{loop_idx}-{v_i}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim point id: {e}")))?;
            let vid = VertexId::mint(format!("fbx:geometry:vertex#trim-{idx}-{loop_idx}-{v_i}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim vertex id: {e}")))?;
            staged_points.push(Point::new(pid.clone(), fp, None));
            staged_vertices.push(Vertex::new(vid.clone(), pid));
            corner_pts.push(pos3);
            corner_vids.push(vid);
        }

        let mut coedge_ids: Vec<CoedgeId> = Vec::with_capacity(count);
        for (s_i, seg) in segs.iter().enumerate() {
            let next_i = s_i.checked_add(1).filter(|&n| n < count).unwrap_or(0);
            let start_pt = corner_pts[s_i];
            let end_pt = corner_pts[next_i];
            let v_start = corner_vids[s_i].clone();
            let v_end = corner_vids[next_i].clone();

            let surf_ref = TrimSurfaceRef {
                order_u,
                order_v,
                knots_u,
                knots_v,
                pts_mm: &pts_mm,
            };
            let Some(edge_curve) = build_3d_edge_curve(seg, &surf_ref, start_pt, end_pt) else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX TrimNurbsSurface `{}` (id {}) failed 3D edge curve construction",
                    resolved.trim.name, resolved.trim.fbx_id
                )));
                return Ok(());
            };

            let Ok(pdeg) = u32::try_from(seg.order.checked_sub(1).unwrap_or(1)) else {
                return Ok(());
            };
            let mut uv_ctrl: Vec<FinitePoint2> = Vec::with_capacity(seg.points.len());
            let mut uv_w: Vec<f64> = Vec::with_capacity(seg.points.len());
            let mut uv_non_unit = false;
            for &[u, v, _z, w] in &seg.points {
                let Some(fp2) = FinitePoint2::new(Point2::new(u, v)) else {
                    return Ok(());
                };
                if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
                    uv_non_unit = true;
                }
                uv_ctrl.push(fp2);
                uv_w.push(w);
            }
            let Ok(pcurve_nurbs) = PcurveNurbs::from_lanes(
                pdeg,
                seg.knots.clone(),
                uv_ctrl,
                uv_non_unit.then_some(uv_w),
                false,
            ) else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX TrimNurbsSurface `{}` (id {}) rejected UV pcurve",
                    resolved.trim.name, resolved.trim.fbx_id
                )));
                return Ok(());
            };

            let e_ord = edge_counter;
            edge_counter = edge_counter
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("FBX trim edge counter overflowed"))?;
            let curve_id = CurveId::mint(format!("fbx:geometry:curve#trim-{idx}-{e_ord}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim curve id: {e}")))?;
            let edge_id = EdgeId::mint(format!("fbx:geometry:edge#trim-{idx}-{e_ord}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim edge id: {e}")))?;
            let pcurve_id = PcurveId::mint(format!("fbx:geometry:pcurve#trim-{idx}-{e_ord}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim pcurve id: {e}")))?;
            let coedge_id = CoedgeId::mint(format!("fbx:geometry:coedge#trim-{idx}-{e_ord}"))
                .map_err(|e| CodecError::malformed(format_args!("fbx trim coedge id: {e}")))?;

            let pcurve_use = PcurveUse::over(pcurve_id.clone(), [seg.t0, seg.t1], false)
                .map_err(|e| CodecError::malformed(format_args!("fbx trim pcurve range: {e}")))?;

            staged_curves.push(Curve::new(
                curve_id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(edge_curve)),
            ));
            let mut edge = Edge::new(
                edge_id.clone(),
                EdgeCarrier::new(Some(curve_id), Some([seg.t0, seg.t1]))
                    .map_err(CodecError::malformed)?,
            );
            edge.ends = Some(EdgeEnds::new(v_start, v_end));
            staged_edges.push(edge);
            staged_pcurves.push(Pcurve {
                id: pcurve_id,
                geometry: PcurveGeometry::Nurbs {
                    nurbs: pcurve_nurbs,
                },
                metadata: PcurveMetadata::default(),
            });
            staged_coedges.push(Coedge {
                pcurves: vec![pcurve_use],
                ..Coedge::new(
                    coedge_id.clone(),
                    loop_id.clone(),
                    edge_id,
                    coedge_id.clone(),
                    Sense::Forward,
                )
            });
            coedge_ids.push(coedge_id);
        }

        let ring = LoopRing::new(coedge_ids, Vec::new())
            .map_err(|_| CodecError::malformed("FBX trim loop ring invalid"))?;
        staged_loops.push(Loop {
            id: loop_id.clone(),
            face: face_id.clone(),
            boundary: LoopBoundary::Ring(ring),
        });
        loop_ids.push(loop_id);
    }

    let outer_loop_id = loop_ids.remove(0);
    let inner_loop_ids = loop_ids;

    let surf_id = SurfaceId::mint(format!("fbx:geometry:surface#trim-{idx}"))
        .map_err(|e| CodecError::malformed(format_args!("fbx trim surface id: {e}")))?;
    let body_id = BodyId::mint(format!("fbx:geometry:body#trim-{idx}"))
        .map_err(|e| CodecError::malformed(format_args!("fbx trim body id: {e}")))?;
    let region_id = RegionId::mint(format!("fbx:geometry:region#trim-{idx}"))
        .map_err(|e| CodecError::malformed(format_args!("fbx trim region id: {e}")))?;
    let shell_id = ShellId::mint(format!("fbx:geometry:shell#trim-{idx}"))
        .map_err(|e| CodecError::malformed(format_args!("fbx trim shell id: {e}")))?;

    let entity_count = staged_points
        .len()
        .checked_add(staged_vertices.len())
        .and_then(|c| c.checked_add(staged_curves.len()))
        .and_then(|c| c.checked_add(staged_edges.len()))
        .and_then(|c| c.checked_add(staged_pcurves.len()))
        .and_then(|c| c.checked_add(staged_coedges.len()))
        .and_then(|c| c.checked_add(staged_loops.len()))
        .and_then(|c| c.checked_add(5))
        .ok_or_else(|| CodecError::malformed("FBX trim entity count overflowed"))?;
    let entity_count_u64 = u64::try_from(entity_count)
        .map_err(|_| CodecError::malformed("FBX trim entity count overflowed u64"))?;
    ctx.charge_entities(entity_count_u64, "FBX trimmed NURBS sheet body")?;

    ir.geometry.points.extend(staged_points);
    ir.geometry.vertices.extend(staged_vertices);
    ir.geometry.curves.extend(staged_curves);
    ir.geometry.edges.extend(staged_edges);
    ir.geometry.pcurves.extend(staged_pcurves);
    ir.geometry.coedges.extend(staged_coedges);
    ir.geometry.loops.extend(staged_loops);

    ir.geometry.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs_surface)),
    ));
    let sense = if resolved.trim.flip_normals {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    let mut face = Face::new(
        face_id,
        shell_id.clone(),
        surf_id,
        sense,
        FaceLoops::classified(outer_loop_id, inner_loop_ids),
    );
    if !resolved.trim.name.trim().is_empty() {
        face.name = Some(resolved.trim.name.clone());
    }
    ir.geometry.faces.push(face);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
    if !resolved.trim.name.trim().is_empty() {
        body.name = Some(resolved.trim.name.clone());
    }
    ir.geometry.bodies.push(body);
    owner_def.bodies.push(body_id);
    Ok(())
}
