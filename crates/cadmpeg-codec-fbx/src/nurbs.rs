// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX `NurbsCurve` and `NurbsSurface` exact geometry parsing and
//! CADIR wire/sheet `Body` lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CurveId, EdgeId, FaceId, PointId, RegionId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Point, Region, Sense, Shell,
    Vertex,
};
use cadmpeg_ir::CadIr;

use crate::ast::{FbxNode, FbxProperty};
use crate::loss::FbxLossCode;

/// Maximum number of control points accepted in a single FBX NURBS curve or surface.
// resource-cap: MAX_NURBS_CONTROL_POINTS = 2
pub(crate) const MAX_NURBS_CONTROL_POINTS: usize = 65_536;

/// Tolerance for checking clamped endpoint knot multiplicity and closed curve endpoints.
pub(crate) const KNOT_CLAMP_EPS: f64 = 1e-9;

/// Tolerance for checking whether a curve's weights are all unit polynomial weights.
pub(crate) const UNIT_WEIGHT_EPS: f64 = 1e-12;

/// Parsed exact FBX `NurbsCurve` or `NurbsSurface` geometry.
#[derive(Debug, Clone)]
pub(crate) enum FbxNurbsGeometry {
    Curve {
        fbx_id: i64,
        name: String,
        order: usize,
        knots: Vec<f64>,
        /// Homogeneous control points `(x, y, z, w)`.
        points: Vec<[f64; 4]>,
        closed: bool,
    },
    Surface {
        fbx_id: i64,
        name: String,
        order_u: usize,
        order_v: usize,
        knots_u: Vec<f64>,
        knots_v: Vec<f64>,
        /// Homogeneous control points `(x, y, z, w)` with U varying fastest (`v * nu + u`).
        points: Vec<[f64; 4]>,
    },
}

impl FbxNurbsGeometry {
    pub(crate) fn fbx_id(&self) -> i64 {
        match self {
            Self::Curve { fbx_id, .. } | Self::Surface { fbx_id, .. } => *fbx_id,
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Curve { name, .. } | Self::Surface { name, .. } => name.as_str(),
        }
    }
}

fn read_form_str(node: &FbxNode, name: &str) -> Option<String> {
    node.child(name)
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
}

fn read_order(node: &FbxNode, name: &str) -> Option<usize> {
    let raw = node
        .child(name)
        .and_then(|n| n.properties.first())
        .and_then(FbxProperty::as_i64)?;
    let order = usize::try_from(raw).ok()?;
    (order >= 2).then_some(order)
}

fn read_homogeneous_points(node: &FbxNode) -> Option<Vec<[f64; 4]>> {
    let raw = node.child("Points")?.extract_f64_values()?;
    if raw.is_empty() || !raw.len().is_multiple_of(4) {
        return None;
    }
    let count = raw.len() / 4;
    if count > MAX_NURBS_CONTROL_POINTS {
        return None;
    }
    let points = raw
        .chunks_exact(4)
        .map(|c| [c[0], c[1], c[2], c[3]])
        .collect::<Vec<_>>();
    Some(points)
}

fn is_clamped_knots(knots: &[f64], order: usize, count: usize) -> bool {
    let Some(expected_len) = count.checked_add(order) else {
        return false;
    };
    if knots.len() != expected_len || order < 2 || count < order {
        return false;
    }
    if knots.iter().any(|k| !k.is_finite()) {
        return false;
    }
    if knots.windows(2).any(|w| w[1] < w[0]) {
        return false;
    }
    let Some(first) = knots.first().copied() else {
        return false;
    };
    let Some(last) = knots.last().copied() else {
        return false;
    };
    let start_clamped = knots[..order]
        .iter()
        .all(|&k| (k - first).abs() <= KNOT_CLAMP_EPS);
    let Some(tail_start) = knots.len().checked_sub(order) else {
        return false;
    };
    let end_clamped = knots[tail_start..]
        .iter()
        .all(|&k| (k - last).abs() <= KNOT_CLAMP_EPS);
    let Some(degree) = order.checked_sub(1) else {
        return false;
    };
    let domain_ok = knots[count] > knots[degree];
    start_clamped && end_clamped && domain_ok
}

fn is_supported_form(form: Option<&str>) -> bool {
    matches!(form, None | Some("open" | "closed" | "periodic" | ""))
}

fn is_periodic_or_closed_form(form: Option<&str>) -> bool {
    matches!(form, Some("closed" | "periodic"))
}

fn is_valid_unclamped_knots(knots: &[f64], order: usize, count: usize) -> bool {
    let Some(expected_len) = count.checked_add(order) else {
        return false;
    };
    if knots.len() != expected_len || order < 2 || count < order {
        return false;
    }
    if knots.iter().any(|k| !k.is_finite()) {
        return false;
    }
    if knots.windows(2).any(|w| w[1] < w[0]) {
        return false;
    }
    let Some(degree) = order.checked_sub(1) else {
        return false;
    };
    knots[count] > knots[degree]
}

fn insert_knot_homogeneous(
    knots: &[f64],
    hpts: &[[f64; 4]],
    degree: usize,
    span: usize,
    u: f64,
) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let n = hpts.len();
    if n >= MAX_NURBS_CONTROL_POINTS || span < degree || span >= n {
        return None;
    }
    let new_knot_len = knots.len().checked_add(1)?;
    let new_pt_len = n.checked_add(1)?;
    let mut new_knots = Vec::with_capacity(new_knot_len);
    let split = span.checked_add(1)?;
    new_knots.extend_from_slice(&knots[..split]);
    new_knots.push(u);
    new_knots.extend_from_slice(&knots[split..]);

    let mut new_pts = Vec::with_capacity(new_pt_len);
    let copy_end = span.checked_sub(degree)?.checked_add(1)?;
    new_pts.extend_from_slice(&hpts[..copy_end]);
    for i in copy_end..=span {
        let i_prev = i.checked_sub(1)?;
        let i_plus_deg = i.checked_add(degree)?;
        let denom = knots.get(i_plus_deg)? - knots.get(i)?;
        if !denom.is_finite() || denom.abs() <= 1e-30 {
            return None;
        }
        let alpha = (u - knots[i]) / denom;
        let one_minus = 1.0 - alpha;
        let a = hpts.get(i)?;
        let b = hpts.get(i_prev)?;
        let blended = [
            alpha * a[0] + one_minus * b[0],
            alpha * a[1] + one_minus * b[1],
            alpha * a[2] + one_minus * b[2],
            alpha * a[3] + one_minus * b[3],
        ];
        if !blended.iter().all(|c| c.is_finite()) {
            return None;
        }
        new_pts.push(blended);
    }
    new_pts.extend_from_slice(&hpts[span..]);
    Some((new_knots, new_pts))
}

/// Clamps an unclamped or periodic homogeneous B-spline `(knots, hpts)` to its
/// active parameter domain `[knots[degree], knots[n]]` using exact Boehm knot
/// insertion. Already-clamped inputs are returned unchanged.
pub(crate) fn clamp_axis_homogeneous(
    mut knots: Vec<f64>,
    mut hpts: Vec<[f64; 4]>,
    order: usize,
) -> Option<(Vec<f64>, Vec<[f64; 4]>)> {
    let degree = order.checked_sub(1)?;
    if !is_valid_unclamped_knots(&knots, order, hpts.len()) {
        return None;
    }
    if is_clamped_knots(&knots, order, hpts.len()) {
        return Some((knots, hpts));
    }

    let t0 = knots[degree];
    let t1 = knots[hpts.len()];
    if !t0.is_finite() || !t1.is_finite() || t1 <= t0 {
        return None;
    }

    // Clamp left boundary t0 unless already clamped with multiplicity >= order.
    let left_already_clamped = knots[..order]
        .iter()
        .all(|&k| (k - t0).abs() <= KNOT_CLAMP_EPS);
    if !left_already_clamped {
        let mut left_mult = knots
            .iter()
            .filter(|&&k| (k - t0).abs() <= KNOT_CLAMP_EPS)
            .count();
        // Find span s with knots[s] <= t0 < knots[s+1].
        let find_left_span = |ks: &[f64]| -> Option<usize> {
            for s in degree..ks.len().checked_sub(order)? {
                if ks[s] <= t0 + KNOT_CLAMP_EPS && ks[s.checked_add(1)?] > t0 + KNOT_CLAMP_EPS {
                    return Some(s);
                }
            }
            None
        };
        while left_mult < degree {
            let s = find_left_span(&knots)?;
            let (next_k, next_p) = insert_knot_homogeneous(&knots, &hpts, degree, s, t0)?;
            knots = next_k;
            hpts = next_p;
            left_mult = left_mult.checked_add(1)?;
        }

        // Trim left ghost knots & control points if knots[0] < t0.
        let first_t0 = knots
            .iter()
            .position(|&k| (k - t0).abs() <= KNOT_CLAMP_EPS)?;
        if first_t0 >= 1 {
            let drop_count = first_t0.checked_sub(1)?;
            knots.drain(..drop_count);
            hpts.drain(..drop_count);
            knots[0] = t0;
        } else if knots[0] < t0 {
            knots[0] = t0;
        }
    }

    // Clamp right boundary t1 unless already clamped with multiplicity >= order.
    let tail_start = knots.len().checked_sub(order)?;
    let right_already_clamped = knots[tail_start..]
        .iter()
        .all(|&k| (k - t1).abs() <= KNOT_CLAMP_EPS);
    if !right_already_clamped {
        let mut right_mult = knots
            .iter()
            .filter(|&&k| (k - t1).abs() <= KNOT_CLAMP_EPS)
            .count();
        let find_right_span = |ks: &[f64]| -> Option<usize> {
            let limit = ks.len().checked_sub(order)?;
            for s in (degree..limit).rev() {
                if ks[s] < t1 - KNOT_CLAMP_EPS && ks[s.checked_add(1)?] >= t1 - KNOT_CLAMP_EPS {
                    return Some(s);
                }
            }
            None
        };
        while right_mult < degree {
            let s = find_right_span(&knots)?;
            let (next_k, next_p) = insert_knot_homogeneous(&knots, &hpts, degree, s, t1)?;
            knots = next_k;
            hpts = next_p;
            right_mult = right_mult.checked_add(1)?;
        }

        // Trim right ghost knots & control points.
        let last_t1 = knots
            .iter()
            .rposition(|&k| (k - t1).abs() <= KNOT_CLAMP_EPS)?;
        let keep_pts = last_t1.checked_sub(degree)?.checked_add(1)?;
        let keep_knots = keep_pts.checked_add(order)?;
        if keep_pts > hpts.len() || keep_knots > knots.len() {
            return None;
        }
        hpts.truncate(keep_pts);
        knots.truncate(keep_knots);
        if let Some(last) = knots.last_mut() {
            *last = t1;
        }
    }
    // Snap boundary knot multiplicities to exact t0 / t1 within epsilon.
    for k in &mut knots[..order] {
        if (*k - t0).abs() <= KNOT_CLAMP_EPS {
            *k = t0;
        }
    }
    let tail_start = knots.len().checked_sub(order)?;
    for k in &mut knots[tail_start..] {
        if (*k - t1).abs() <= KNOT_CLAMP_EPS {
            *k = t1;
        }
    }

    if !is_clamped_knots(&knots, order, hpts.len()) {
        return None;
    }
    Some((knots, hpts))
}

fn to_homogeneous(pts: &[[f64; 4]]) -> Option<Vec<[f64; 4]>> {
    let mut out = Vec::with_capacity(pts.len());
    for &[x, y, z, w] in pts {
        if !x.is_finite() || !y.is_finite() || !z.is_finite() || !w.is_finite() || w <= 0.0 {
            return None;
        }
        let h = [x * w, y * w, z * w, w];
        if !h.iter().all(|c| c.is_finite()) {
            return None;
        }
        out.push(h);
    }
    Some(out)
}

fn from_homogeneous(hpts: &[[f64; 4]]) -> Option<Vec<[f64; 4]>> {
    let mut out = Vec::with_capacity(hpts.len());
    for &[wx, wy, wz, w] in hpts {
        if !w.is_finite() || w <= 0.0 {
            return None;
        }
        let p = [wx / w, wy / w, wz / w, w];
        if !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        out.push(p);
    }
    Some(out)
}

/// Normalizes an optional periodic short control-point list (`knots.len() == k + 2 * order - 1`)
/// by wrapping the first `order - 1` points onto the end.
fn maybe_wrap_periodic_points(
    mut points: Vec<[f64; 4]>,
    knots_len: usize,
    order: usize,
    periodic: bool,
) -> Option<Vec<[f64; 4]>> {
    let degree = order.checked_sub(1)?;
    if knots_len == points.len().checked_add(order)? {
        return Some(points);
    }
    if periodic
        && points.len() >= degree
        && knots_len == points.len().checked_add(order)?.checked_add(degree)?
    {
        if points.len().checked_add(degree)? > MAX_NURBS_CONTROL_POINTS {
            return None;
        }
        let wrap: Vec<[f64; 4]> = points[..degree].to_vec();
        points.extend(wrap);
        return Some(points);
    }
    None
}

/// Evaluates a clamped B-spline curve in homogeneous 4D coordinates via de Boor's algorithm.
pub(crate) fn eval_clamped_bspline_homogeneous(
    knots: &[f64],
    pts: &[[f64; 4]],
    order: usize,
    param: f64,
) -> Option<[f64; 4]> {
    let degree = order.checked_sub(1)?;
    let count = pts.len();
    if knots.len() != count.checked_add(order)? || order < 2 || count < order || !param.is_finite()
    {
        return None;
    }
    let t0 = knots[degree];
    let t1 = knots[count];
    let clamped_u = param.clamp(t0, t1);
    let last_span = count.checked_sub(1)?;
    let mut span = last_span;
    if clamped_u < t1 {
        for s in degree..count {
            if clamped_u >= knots[s] && clamped_u < knots[s.checked_add(1)?] {
                span = s;
                break;
            }
        }
    }
    let start = span.checked_sub(degree)?;
    let mut work: Vec<[f64; 4]> = Vec::with_capacity(order);
    for j in 0..=degree {
        let pt = *pts.get(start.checked_add(j)?)?;
        work.push([pt[0] * pt[3], pt[1] * pt[3], pt[2] * pt[3], pt[3]]);
    }
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let left = start.checked_add(j)?;
            let right = left.checked_add(order)?.checked_sub(r)?;
            let denom = knots[right] - knots[left];
            let alpha = if denom.abs() <= 1e-30 {
                0.0
            } else {
                (clamped_u - knots[left]) / denom
            };
            let prev = work[j.checked_sub(1)?];
            let curr = work[j];
            work[j] = [
                (1.0 - alpha) * prev[0] + alpha * curr[0],
                (1.0 - alpha) * prev[1] + alpha * curr[1],
                (1.0 - alpha) * prev[2] + alpha * curr[2],
                (1.0 - alpha) * prev[3] + alpha * curr[3],
            ];
        }
    }
    let out = work[degree];
    if !out[3].is_finite() || out[3] <= 0.0 {
        return None;
    }
    let inv_w = 1.0 / out[3];
    let res = [out[0] * inv_w, out[1] * inv_w, out[2] * inv_w, out[3]];
    res.iter().all(|c| c.is_finite()).then_some(res)
}

/// Evaluates a clamped tensor-product NURBS surface `(u_knots, v_knots, grid_u_v)`
/// where `grid_u_v[u][v]` holds un-multiplied `[x, y, z, w]`.
pub(crate) fn eval_nurbs_surface_point(
    order_u: usize,
    order_v: usize,
    knots_u: &[f64],
    knots_v: &[f64],
    pts_u_fastest: &[[f64; 4]],
    u: f64,
    v: f64,
) -> Option<[f64; 3]> {
    let nu = knots_u.len().checked_sub(order_u)?;
    let nv = knots_v.len().checked_sub(order_v)?;
    if nu.checked_mul(nv) != Some(pts_u_fastest.len()) {
        return None;
    }
    // Evaluate along U for each V row, keeping homogeneous coordinates.
    let mut col = Vec::with_capacity(nv);
    for iv in 0..nv {
        let base = iv.checked_mul(nu)?;
        let row = &pts_u_fastest[base..base.checked_add(nu)?];
        let pt = eval_clamped_bspline_homogeneous(knots_u, row, order_u, u)?;
        col.push(pt);
    }
    let final_pt = eval_clamped_bspline_homogeneous(knots_v, &col, order_v, v)?;
    Some([final_pt[0], final_pt[1], final_pt[2]])
}

/// Attempts to parse an FBX `NurbsCurve` node. Supports open, closed, periodic,
/// and unclamped knot vectors via exact Boehm clamping.
/// Returns `None` only for invalid or degenerate curves (caller emits
/// `fbx/geometry.nurbs-subd-not-transferred`).
pub(crate) fn parse_nurbs_curve(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
) -> Option<FbxNurbsGeometry> {
    let form = read_form_str(node, "Form");
    if !is_supported_form(form.as_deref()) {
        return None;
    }
    let closed = is_periodic_or_closed_form(form.as_deref());
    let order = read_order(node, "Order")?;
    let knots = node.child("KnotVector")?.extract_f64_values()?;
    let raw_points = read_homogeneous_points(node)?;
    let points = maybe_wrap_periodic_points(raw_points, knots.len(), order, closed)?;
    if !is_valid_unclamped_knots(&knots, order, points.len()) {
        return None;
    }
    let (clamped_knots, clamped_pts) = if is_clamped_knots(&knots, order, points.len()) {
        if points
            .iter()
            .any(|p| !p.iter().all(|c| c.is_finite()) || p[3] <= 0.0)
        {
            return None;
        }
        (knots, points)
    } else {
        let hpts = to_homogeneous(&points)?;
        let (ck, ch) = clamp_axis_homogeneous(knots, hpts, order)?;
        (ck, from_homogeneous(&ch)?)
    };
    Some(FbxNurbsGeometry::Curve {
        fbx_id,
        name,
        order,
        knots: clamped_knots,
        points: clamped_pts,
        closed,
    })
}

/// Attempts to parse an FBX `NurbsSurface` node. Supports open, closed, periodic,
/// and unclamped knot vectors along either axis via exact Boehm clamping.
/// Returns `None` only for invalid or degenerate surfaces (caller emits
/// `fbx/geometry.nurbs-subd-not-transferred`).
pub(crate) fn parse_nurbs_surface(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
) -> Option<FbxNurbsGeometry> {
    let form_u = read_form_str(node, "FormU");
    let form_v = read_form_str(node, "FormV");
    if !is_supported_form(form_u.as_deref()) || !is_supported_form(form_v.as_deref()) {
        return None;
    }
    let periodic_u = is_periodic_or_closed_form(form_u.as_deref());
    let periodic_v = is_periodic_or_closed_form(form_v.as_deref());
    let order_u = read_order(node, "OrderU")?;
    let order_v = read_order(node, "OrderV")?;
    let knots_u = node.child("KnotVectorU")?.extract_f64_values()?;
    let knots_v = node.child("KnotVectorV")?.extract_f64_values()?;
    let mut points = read_homogeneous_points(node)?;

    let mut nu = knots_u.len().checked_sub(order_u)?;
    let mut nv = knots_v.len().checked_sub(order_v)?;

    // Support short periodic surfaces where the last `order - 1` rows/columns are omitted.
    if nu.checked_mul(nv) != Some(points.len()) {
        let deg_u = order_u.checked_sub(1)?;
        let deg_v = order_v.checked_sub(1)?;
        let base_nu = if periodic_u && nu > deg_u {
            nu.checked_sub(deg_u)?
        } else {
            nu
        };
        let base_nv = if periodic_v && nv > deg_v {
            nv.checked_sub(deg_v)?
        } else {
            nv
        };
        if base_nu.checked_mul(base_nv) != Some(points.len())
            || nu.checked_mul(nv)? > MAX_NURBS_CONTROL_POINTS
        {
            return None;
        }
        let mut expanded = Vec::with_capacity(nu.checked_mul(nv)?);
        for v in 0..nv {
            let src_v = v.checked_rem(base_nv)?;
            for u in 0..nu {
                let src_u = u.checked_rem(base_nu)?;
                let idx = src_v.checked_mul(base_nu)?.checked_add(src_u)?;
                expanded.push(points[idx]);
            }
        }
        points = expanded;
    }

    if !is_valid_unclamped_knots(&knots_u, order_u, nu)
        || !is_valid_unclamped_knots(&knots_v, order_v, nv)
    {
        return None;
    }
    if points
        .iter()
        .any(|p| !p.iter().all(|c| c.is_finite()) || p[3] <= 0.0)
    {
        return None;
    }

    let need_clamp_u = !is_clamped_knots(&knots_u, order_u, nu);
    let need_clamp_v = !is_clamped_knots(&knots_v, order_v, nv);

    let (final_ku, final_kv, final_pts) = if !need_clamp_u && !need_clamp_v {
        (knots_u, knots_v, points)
    } else {
        let mut hpts = to_homogeneous(&points)?;
        let mut cur_ku = knots_u;
        let mut cur_kv = knots_v;

        // Clamp along U for every V row.
        if need_clamp_u {
            let mut next_rows: Vec<Vec<[f64; 4]>> = Vec::with_capacity(nv);
            let mut new_ku = None;
            let mut new_nu = nu;
            for iv in 0..nv {
                let base = iv.checked_mul(nu)?;
                let row = hpts[base..base.checked_add(nu)?].to_vec();
                let (ck, ch) = clamp_axis_homogeneous(cur_ku.clone(), row, order_u)?;
                if new_ku.is_none() {
                    new_nu = ch.len();
                    new_ku = Some(ck);
                } else if ch.len() != new_nu {
                    return None;
                }
                next_rows.push(ch);
            }
            cur_ku = new_ku?;
            nu = new_nu;
            if nu.checked_mul(nv)? > MAX_NURBS_CONTROL_POINTS {
                return None;
            }
            let mut flat = Vec::with_capacity(nu.checked_mul(nv)?);
            for row in next_rows {
                flat.extend(row);
            }
            hpts = flat;
        }

        // Clamp along V for every U column.
        if need_clamp_v {
            let mut next_cols: Vec<Vec<[f64; 4]>> = Vec::with_capacity(nu);
            let mut new_kv = None;
            let mut new_nv = nv;
            for iu in 0..nu {
                let mut col = Vec::with_capacity(nv);
                for iv in 0..nv {
                    let idx = iv.checked_mul(nu)?.checked_add(iu)?;
                    col.push(hpts[idx]);
                }
                let (ck, ch) = clamp_axis_homogeneous(cur_kv.clone(), col, order_v)?;
                if new_kv.is_none() {
                    new_nv = ch.len();
                    new_kv = Some(ck);
                } else if ch.len() != new_nv {
                    return None;
                }
                next_cols.push(ch);
            }
            cur_kv = new_kv?;
            nv = new_nv;
            if nu.checked_mul(nv)? > MAX_NURBS_CONTROL_POINTS {
                return None;
            }
            let total_pts = nu.checked_mul(nv)?;
            let mut flat = Vec::with_capacity(total_pts);
            flat.resize(total_pts, [0.0_f64; 4]);
            for (iu, col) in next_cols.into_iter().enumerate() {
                for (iv, pt) in col.into_iter().enumerate() {
                    let idx = iv.checked_mul(nu)?.checked_add(iu)?;
                    flat[idx] = pt;
                }
            }
            hpts = flat;
        }

        (cur_ku, cur_kv, from_homogeneous(&hpts)?)
    };

    Some(FbxNurbsGeometry::Surface {
        fbx_id,
        name,
        order_u,
        order_v,
        knots_u: final_ku,
        knots_v: final_kv,
        points: final_pts,
    })
}

pub(crate) fn apply_affine(rows: Option<&[[f64; 4]; 3]>, pt: [f64; 3]) -> [f64; 3] {
    match rows {
        Some(m) => [
            m[0][0] * pt[0] + m[0][1] * pt[1] + m[0][2] * pt[2] + m[0][3],
            m[1][0] * pt[0] + m[1][1] * pt[1] + m[1][2] * pt[2] + m[1][3],
            m[2][0] * pt[0] + m[2][1] * pt[1] + m[2][2] * pt[2] + m[2][3],
        ],
        None => pt,
    }
}

/// Shared placement context for lowering a parsed FBX NURBS geometry.
pub(crate) struct NurbsEmitEnv<'a> {
    pub(crate) nurbs_idx: usize,
    pub(crate) scale_to_mm: f64,
    pub(crate) geom_offset_rows: Option<&'a [[f64; 4]; 3]>,
}

/// Lowers one parsed exact FBX NURBS curve or surface into CADIR wire/sheet
/// geometry and attaches the resulting [`BodyId`] to `owner_def`.
pub(crate) fn emit_nurbs_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    match geom {
        FbxNurbsGeometry::Curve { .. } => emit_curve_body(ctx, geom, env, owner_def, ir, losses),
        FbxNurbsGeometry::Surface { .. } => {
            emit_surface_body(ctx, geom, env, owner_def, ir, losses)
        }
    }
}

fn emit_curve_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FbxNurbsGeometry::Curve {
        fbx_id,
        name,
        order,
        knots,
        points,
        closed,
    } = geom
    else {
        return Ok(());
    };
    let fbx_id = *fbx_id;
    let order = *order;
    let closed = *closed;
    let nurbs_idx = env.nurbs_idx;
    let scale_to_mm = env.scale_to_mm;
    let geom_offset_rows = env.geom_offset_rows;
    let Some(degree_usize) = order.checked_sub(1) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsCurve `{name}` (id {fbx_id}) has invalid order {order}"
        )));
        return Ok(());
    };
    let Ok(degree) = u32::try_from(degree_usize) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsCurve `{name}` (id {fbx_id}) degree exceeds u32"
        )));
        return Ok(());
    };

    let mut ctrl_pts = Vec::with_capacity(points.len());
    let mut weights = Vec::with_capacity(points.len());
    let mut has_non_unit_weight = false;
    for &[x, y, z, w] in points {
        let scaled = [x * scale_to_mm, y * scale_to_mm, z * scale_to_mm];
        let [tx, ty, tz] = apply_affine(geom_offset_rows, scaled);
        if !tx.is_finite() || !ty.is_finite() || !tz.is_finite() || !w.is_finite() || w <= 0.0 {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsCurve `{name}` (id {fbx_id}) contains non-finite coordinate or non-positive weight"
            )));
            return Ok(());
        }
        if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
            has_non_unit_weight = true;
        }
        ctrl_pts.push(Point3::new(tx, ty, tz));
        weights.push(w);
    }

    let weight_lane = has_non_unit_weight.then_some(weights);
    let nurbs = match NurbsCurve::from_lanes(degree, knots.clone(), ctrl_pts, weight_lane, false) {
        Ok(curve) => curve,
        Err(err) => {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsCurve `{name}` (id {fbx_id}) rejected: {err}"
            )));
            return Ok(());
        }
    };

    let t0 = knots[degree_usize];
    let t1 = knots[points.len()];
    let Some(first_pt) = nurbs.pole_rows().point_at(0) else {
        return Ok(());
    };
    let Some(last_idx) = nurbs.pole_rows().count().checked_sub(1) else {
        return Ok(());
    };
    let Some(last_pt) = nurbs.pole_rows().point_at(last_idx) else {
        return Ok(());
    };
    let endpoints_coincident = first_pt.get().distance(last_pt.get()) <= KNOT_CLAMP_EPS;
    let treat_closed = closed && endpoints_coincident;

    let curve_id = CurveId::mint(format!("fbx:geometry:curve#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx curve id: {err}")))?;
    let edge_id = EdgeId::mint(format!("fbx:geometry:edge#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx edge id: {err}")))?;
    let p0_id = PointId::mint(format!("fbx:geometry:point#nurbs-{nurbs_idx}-0"))
        .map_err(|err| CodecError::malformed(format_args!("fbx point id: {err}")))?;
    let v0_id = VertexId::mint(format!("fbx:geometry:vertex#nurbs-{nurbs_idx}-0"))
        .map_err(|err| CodecError::malformed(format_args!("fbx vertex id: {err}")))?;
    let body_id = BodyId::mint(format!("fbx:geometry:body#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx body id: {err}")))?;
    let region_id = RegionId::mint(format!("fbx:geometry:region#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx region id: {err}")))?;
    let shell_id = ShellId::mint(format!("fbx:geometry:shell#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx shell id: {err}")))?;

    let ends = if treat_closed {
        ctx.charge_entities(4, "FBX closed NURBS curve")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first_pt, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        EdgeEnds::new(v0_id.clone(), v0_id)
    } else {
        let p1_id = PointId::mint(format!("fbx:geometry:point#nurbs-{nurbs_idx}-1"))
            .map_err(|err| CodecError::malformed(format_args!("fbx point id: {err}")))?;
        let v1_id = VertexId::mint(format!("fbx:geometry:vertex#nurbs-{nurbs_idx}-1"))
            .map_err(|err| CodecError::malformed(format_args!("fbx vertex id: {err}")))?;
        ctx.charge_entities(6, "FBX open NURBS curve")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first_pt, None));
        ir.geometry
            .points
            .push(Point::new(p1_id.clone(), last_pt, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        ir.geometry.vertices.push(Vertex::new(v1_id.clone(), p1_id));
        EdgeEnds::new(v0_id, v1_id)
    };

    ir.geometry.curves.push(Curve::new(
        curve_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)),
    ));
    let mut edge = Edge::new(
        edge_id.clone(),
        EdgeCarrier::new(Some(curve_id), Some([t0, t1])).map_err(CodecError::malformed)?,
    );
    edge.ends = Some(ends);
    ir.geometry.edges.push(edge);

    ctx.charge_entities(3, "FBX NURBS wire body")?;
    let wire_ids = WireBodyIds {
        body: body_id.clone(),
        region: region_id,
        shell: shell_id,
    };
    if let Some(body) = ir
        .geometry
        .push_wire_body(wire_ids, vec![edge_id], Vec::new())
    {
        if !name.trim().is_empty() {
            body.name = Some(name.to_owned());
        }
    }
    owner_def.bodies.push(body_id);
    Ok(())
}

fn emit_surface_body(
    ctx: &DecodeContext<'_>,
    geom: &FbxNurbsGeometry,
    env: &NurbsEmitEnv<'_>,
    owner_def: &mut ProductDefinition,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FbxNurbsGeometry::Surface {
        fbx_id,
        name,
        order_u,
        order_v,
        knots_u,
        knots_v,
        points,
    } = geom
    else {
        return Ok(());
    };
    let fbx_id = *fbx_id;
    let order_u = *order_u;
    let order_v = *order_v;
    let nurbs_idx = env.nurbs_idx;
    let scale_to_mm = env.scale_to_mm;
    let geom_offset_rows = env.geom_offset_rows;
    let (Some(deg_u_usize), Some(deg_v_usize)) = (order_u.checked_sub(1), order_v.checked_sub(1))
    else {
        return Ok(());
    };
    let (Ok(deg_u), Ok(deg_v)) = (u32::try_from(deg_u_usize), u32::try_from(deg_v_usize)) else {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX NurbsSurface `{name}` (id {fbx_id}) degree exceeds u32"
        )));
        return Ok(());
    };
    let (Some(nu), Some(nv)) = (
        knots_u.len().checked_sub(order_u),
        knots_v.len().checked_sub(order_v),
    ) else {
        return Ok(());
    };

    // FBX stores NurbsSurface control points with U varying fastest (v * nu + u);
    // CADIR expects outer index U and inner index V (grid[u][v]).
    let mut grid_pts: Vec<Vec<FinitePoint3>> = Vec::with_capacity(nu);
    let mut grid_weights: Vec<Vec<f64>> = Vec::with_capacity(nu);
    let mut has_non_unit_weight = false;

    for u in 0..nu {
        let mut col_pts = Vec::with_capacity(nv);
        let mut col_w = Vec::with_capacity(nv);
        for v in 0..nv {
            let Some(flat_idx) = v.checked_mul(nu).and_then(|base| base.checked_add(u)) else {
                return Ok(());
            };
            let Some(&[x, y, z, w]) = points.get(flat_idx) else {
                return Ok(());
            };
            let scaled = [x * scale_to_mm, y * scale_to_mm, z * scale_to_mm];
            let [tx, ty, tz] = apply_affine(geom_offset_rows, scaled);
            let Some(fp) = FinitePoint3::new(Point3::new(tx, ty, tz)) else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX NurbsSurface `{name}` (id {fbx_id}) contains non-finite control point"
                )));
                return Ok(());
            };
            if !w.is_finite() || w <= 0.0 {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX NurbsSurface `{name}` (id {fbx_id}) contains non-positive weight"
                )));
                return Ok(());
            }
            if (w - 1.0).abs() > UNIT_WEIGHT_EPS {
                has_non_unit_weight = true;
            }
            col_pts.push(fp);
            col_w.push(w);
        }
        grid_pts.push(col_pts);
        grid_weights.push(col_w);
    }

    let lanes = NurbsSurfaceLanes::new(grid_pts, has_non_unit_weight.then_some(grid_weights));
    let u_axis = NurbsSurfaceAxis::new(deg_u, knots_u.clone(), false);
    let v_axis = NurbsSurfaceAxis::new(deg_v, knots_v.clone(), false);
    let nurbs = match NurbsSurface::from_lanes(u_axis, v_axis, lanes, false) {
        Ok(surf) => surf,
        Err(err) => {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX NurbsSurface `{name}` (id {fbx_id}) rejected: {err}"
            )));
            return Ok(());
        }
    };

    let surf_id = SurfaceId::mint(format!("fbx:geometry:surface#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx surface id: {err}")))?;
    let face_id = FaceId::mint(format!("fbx:geometry:face#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx face id: {err}")))?;
    let body_id = BodyId::mint(format!("fbx:geometry:body#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx body id: {err}")))?;
    let region_id = RegionId::mint(format!("fbx:geometry:region#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx region id: {err}")))?;
    let shell_id = ShellId::mint(format!("fbx:geometry:shell#nurbs-{nurbs_idx}"))
        .map_err(|err| CodecError::malformed(format_args!("fbx shell id: {err}")))?;

    ctx.charge_entities(5, "FBX NURBS sheet body")?;
    ir.geometry.surfaces.push(Surface::new(
        surf_id.clone(),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)),
    ));
    let mut face = Face::new(
        face_id,
        shell_id.clone(),
        surf_id,
        Sense::Forward,
        FaceLoops::unspecified(Vec::new()),
    );
    if !name.trim().is_empty() {
        face.name = Some(name.to_owned());
    }
    ir.geometry.faces.push(face);
    ir.geometry
        .shells
        .push(Shell::new(shell_id.clone(), region_id.clone()));
    ir.geometry
        .regions
        .push(Region::new(region_id, body_id.clone(), vec![shell_id]));
    let mut body = Body::new(body_id.clone(), BodyKind::Sheet);
    if !name.trim().is_empty() {
        body.name = Some(name.to_owned());
    }
    ir.geometry.bodies.push(body);
    owner_def.bodies.push(body_id);
    Ok(())
}
