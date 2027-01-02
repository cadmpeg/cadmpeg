// SPDX-License-Identifier: Apache-2.0
//! Exact power-basis to Bézier / clamped B-spline conversion for DIN 66301
//! `CURVE`, `SURF`, and `CONS` piecewise polynomial entities.
//!
//! In DIN 66301 VDA-FS, each curve segment `k` on global parameter interval
//! `[t_k, t_{k+1}]` evaluates over normalized local parameter
//! `w = (t - t_k) / (t_{k+1} - t_k) in [0, 1]` as
//! `P_k(w) = sum_{j=0}^{d} a_{k,j} * w^j`.
//!
//! Converting to the Bernstein (Bézier) basis of degree `D >= d` uses the exact
//! identity:
//! `b_i = sum_{j=0}^{i} (C(i, j) / C(D, j)) * a_j` for `i = 0..=D`,
//! where `a_j = 0` for `j > d` (exact degree elevation).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3};

/// Maximum polynomial order (`degree + 1`) admitted by the binomial table.
/// `C(32, 16) = 601_080_390 <= u32::MAX`, so every coefficient is exact in
/// `u32` and converts losslessly into `f64`.
// resource-cap: MAX_POLY_ORDER = 1
pub(crate) const MAX_POLY_ORDER: usize = 32;

const EPS_JOINT_BASE: f64 = 1.0e-5;
const EPS_JOINT_RELATIVE: f64 = 1.0e-9;
const EPS_PARAM_SNAP: f64 = 1.0e-12;

// resource-cap: MAX_COMPOSE_DEPTH = 2
const MAX_COMPOSE_DEPTH: u32 = 14;

// resource-cap: MAX_COMPOSE_NODES = 2
const MAX_COMPOSE_NODES: usize = 1024;

#[derive(Debug, Clone)]
pub(crate) struct PolyCurveSegment {
    pub(crate) order: usize,
    pub(crate) x: Vec<f64>,
    pub(crate) y: Vec<f64>,
    pub(crate) z: Vec<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct PolySurfPatch {
    pub(crate) u_order: usize,
    pub(crate) v_order: usize,
    /// Coefficients stored in DIN 66301 order: `u`-power varies fastest
    /// (`index = pv * u_order + pu`).
    pub(crate) x: Vec<f64>,
    pub(crate) y: Vec<f64>,
    pub(crate) z: Vec<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct PolyConsSegment {
    pub(crate) order: usize,
    pub(crate) u: Vec<f64>,
    pub(crate) v: Vec<f64>,
}

#[derive(Debug)]
pub(crate) struct CurveConversion {
    pub(crate) runs: Vec<(NurbsCurve, [f64; 2])>,
    pub(crate) discontinuous_joints: usize,
}

#[derive(Debug)]
pub(crate) struct SurfaceConversion {
    pub(crate) surfaces: Vec<NurbsSurface>,
    pub(crate) discontinuous_seams: usize,
}

/// Exact Pascal triangle up to `n = MAX_POLY_ORDER`.
fn binomial_table(max_n: usize) -> Result<Vec<Vec<u32>>, String> {
    if max_n > MAX_POLY_ORDER {
        return Err(format!(
            "polynomial degree {max_n} exceeds {MAX_POLY_ORDER}"
        ));
    }
    let mut table: Vec<Vec<u32>> = Vec::new();
    for n in 0..=max_n {
        let mut row = Vec::new();
        for k in 0..=n {
            if k == 0 || k == n {
                row.push(1_u32);
            } else {
                let prev_idx = n
                    .checked_sub(1)
                    .ok_or_else(|| "binomial row index underflow".to_owned())?;
                let left_idx = k
                    .checked_sub(1)
                    .ok_or_else(|| "binomial column index underflow".to_owned())?;
                let prev = table
                    .get(prev_idx)
                    .ok_or_else(|| "binomial row missing".to_owned())?;
                let left = prev
                    .get(left_idx)
                    .ok_or_else(|| "binomial left entry missing".to_owned())?;
                let right = prev
                    .get(k)
                    .ok_or_else(|| "binomial right entry missing".to_owned())?;
                let entry = left
                    .checked_add(*right)
                    .ok_or_else(|| "binomial coefficient overflow".to_owned())?;
                row.push(entry);
            }
        }
        table.push(row);
    }
    Ok(table)
}

/// Convert 1D power-basis polynomial coefficients `a_0..a_d` on `w in [0, 1]`
/// into exact Bernstein (Bézier) control values of degree `target_degree >= d`.
pub(crate) fn power_to_bezier_1d(coeffs: &[f64], target_degree: usize) -> Result<Vec<f64>, String> {
    let binom = binomial_table(target_degree)?;
    let mut out = Vec::new();
    let target_row = binom
        .get(target_degree)
        .ok_or_else(|| "binomial target row missing".to_owned())?;
    for i in 0..=target_degree {
        let take_len = i
            .checked_add(1)
            .ok_or_else(|| "Bézier summation bound overflow".to_owned())?;
        let row_i = binom
            .get(i)
            .ok_or_else(|| "binomial row missing".to_owned())?;
        let mut sum = 0.0;
        for (j, &a_j) in coeffs.iter().enumerate().take(take_len) {
            let num = f64::from(
                *row_i
                    .get(j)
                    .ok_or_else(|| "binomial numerator missing".to_owned())?,
            );
            let den = f64::from(
                *target_row
                    .get(j)
                    .ok_or_else(|| "binomial denominator missing".to_owned())?,
            );
            sum += (num / den) * a_j;
        }
        out.push(sum);
    }
    Ok(out)
}

/// Convert a 2D tensor-product power-basis patch `(u_order x v_order)` on
/// `[0, 1] x [0, 1]` (with `u` varying fastest: `coeffs[pv * u_order + pu]`)
/// into a `(target_u_deg + 1) x (target_v_deg + 1)` Bézier control grid
/// indexed as `grid[bu][bv]`.
fn power_to_bezier_2d(
    coeffs: &[f64],
    u_order: usize,
    v_order: usize,
    target_u_deg: usize,
    target_v_deg: usize,
) -> Result<Vec<Vec<f64>>, String> {
    let binom_u = binomial_table(target_u_deg)?;
    let binom_v = binomial_table(target_v_deg)?;

    let v_len = target_v_deg
        .checked_add(1)
        .ok_or_else(|| "surface v Bézier count overflow".to_owned())?;

    // Step 1: convert along u for each Bézier index `bu` and stored v power `pv`.
    let v_limit = v_order.min(v_len);
    let binom_u_target = binom_u
        .get(target_u_deg)
        .ok_or_else(|| "surface u target binomial row missing".to_owned())?;
    let mut u_stage: Vec<Vec<f64>> = Vec::new();
    for bu in 0..=target_u_deg {
        let mut row = Vec::new();
        let u_limit = bu
            .checked_add(1)
            .ok_or_else(|| "surface u limit overflow".to_owned())?
            .min(u_order);
        let binom_u_row = binom_u
            .get(bu)
            .ok_or_else(|| "surface u binomial row missing".to_owned())?;
        for pv in 0..v_limit {
            let row_start = pv
                .checked_mul(u_order)
                .ok_or_else(|| "surface coefficient offset overflow".to_owned())?;
            let mut sum = 0.0;
            for (pu, &num) in binom_u_row.iter().enumerate().take(u_limit) {
                let idx = row_start
                    .checked_add(pu)
                    .ok_or_else(|| "surface coefficient index overflow".to_owned())?;
                let &a = coeffs
                    .get(idx)
                    .ok_or_else(|| "surface coefficient index out of range".to_owned())?;
                let den = *binom_u_target
                    .get(pu)
                    .ok_or_else(|| "surface u binomial denominator missing".to_owned())?;
                let ratio = f64::from(num) / f64::from(den);
                sum += ratio * a;
            }
            row.push(sum);
        }
        for _ in v_limit..v_len {
            row.push(0.0);
        }
        u_stage.push(row);
    }

    // Step 2: convert along v for each Bézier index `bu`.
    let binom_v_target = binom_v
        .get(target_v_deg)
        .ok_or_else(|| "surface v target binomial row missing".to_owned())?;
    let mut out = Vec::new();
    for u_row in &u_stage {
        let mut row = Vec::new();
        for bv in 0..=target_v_deg {
            let mut sum = 0.0;
            let pv_limit = bv
                .checked_add(1)
                .ok_or_else(|| "surface v limit overflow".to_owned())?
                .min(v_order);
            let binom_v_row = binom_v
                .get(bv)
                .ok_or_else(|| "surface v binomial row missing".to_owned())?;
            for (pv, &val) in u_row.iter().enumerate().take(pv_limit) {
                let num = *binom_v_row
                    .get(pv)
                    .ok_or_else(|| "surface v binomial numerator missing".to_owned())?;
                let den = *binom_v_target
                    .get(pv)
                    .ok_or_else(|| "surface v binomial denominator missing".to_owned())?;
                let ratio = f64::from(num) / f64::from(den);
                sum += ratio * val;
            }
            row.push(sum);
        }
        out.push(row);
    }
    Ok(out)
}

fn points_match(a: Point3, b: Point3, tolerance: f64) -> bool {
    let mag = [a.x, a.y, a.z, b.x, b.y, b.z]
        .into_iter()
        .fold(1.0_f64, |acc, v| acc.max(v.abs()));
    let limit = tolerance.max(EPS_JOINT_BASE).max(mag * EPS_JOINT_RELATIVE);
    a.distance(b) <= limit
}

fn clamped_bezier_knots(breakpoints: &[f64], degree: usize) -> Result<Vec<f64>, String> {
    let Some(seg_count) = breakpoints.len().checked_sub(1) else {
        return Ok(Vec::new());
    };
    let mut knots = Vec::new();
    if let Some(&first) = breakpoints.first() {
        for _ in 0..=degree {
            knots.push(first);
        }
    }
    if breakpoints.len() > 2 {
        let interior_end = breakpoints
            .len()
            .checked_sub(1)
            .ok_or_else(|| "Bézier breakpoint count underflow".to_owned())?;
        if let Some(interiors) = breakpoints.get(1..interior_end) {
            for &interior in interiors {
                for _ in 0..degree {
                    knots.push(interior);
                }
            }
        }
    }
    if let Some(&last) = breakpoints.last() {
        for _ in 0..=degree {
            knots.push(last);
        }
    }
    Ok(knots)
}

/// Convert a multi-segment DIN 66301 `CURVE` into one or more exact clamped
/// `NurbsCurve` runs (splitting cleanly at any positional discontinuity).
pub(crate) fn curve_to_nurbs(
    knots: &[f64],
    segments: &[PolyCurveSegment],
    scale: f64,
    tolerance: f64,
) -> Result<CurveConversion, String> {
    let expected_knots = segments
        .len()
        .checked_add(1)
        .ok_or_else(|| "curve knot count overflow".to_owned())?;
    if segments.is_empty() || knots.len() != expected_knots {
        return Err("curve knot count does not match segment count".to_owned());
    }
    if !knots.iter().all(|k| k.is_finite())
        || knots
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a >= b))
    {
        return Err("curve breakpoints must be finite and strictly increasing".to_owned());
    }

    let mut max_degree = 1_usize;
    for seg in segments {
        if seg.order == 0 || seg.order > MAX_POLY_ORDER {
            return Err(format!("curve segment order {} out of range", seg.order));
        }
        if seg.x.len() != seg.order || seg.y.len() != seg.order || seg.z.len() != seg.order {
            return Err("curve segment coefficient count mismatch".to_owned());
        }
        let seg_deg = seg
            .order
            .checked_sub(1)
            .ok_or_else(|| "curve segment order underflow".to_owned())?;
        max_degree = max_degree.max(seg_deg);
    }

    let degree_u32 =
        u32::try_from(max_degree).map_err(|_| "curve degree exceeds u32".to_owned())?;
    let mut segment_poles: Vec<Vec<FinitePoint3>> = Vec::new();
    for seg in segments {
        let bx = power_to_bezier_1d(&seg.x, max_degree)?;
        let by = power_to_bezier_1d(&seg.y, max_degree)?;
        let bz = power_to_bezier_1d(&seg.z, max_degree)?;
        let mut pts = Vec::new();
        for ((&px, &py), &pz) in bx.iter().zip(&by).zip(&bz) {
            let p = Point3::new(px * scale, py * scale, pz * scale);
            let fp =
                FinitePoint3::new(p).ok_or_else(|| "curve Bézier pole is non-finite".to_owned())?;
            pts.push(fp);
        }
        segment_poles.push(pts);
    }

    let mut runs = Vec::new();
    let mut discontinuous_joints = 0_usize;
    let mut run_start = 0_usize;

    while run_start < segments.len() {
        let mut run_end = run_start
            .checked_add(1)
            .ok_or_else(|| "curve run index overflow".to_owned())?;
        while run_end < segments.len() {
            let prev_idx = run_end
                .checked_sub(1)
                .ok_or_else(|| "curve run index underflow".to_owned())?;
            let prev_end = segment_poles
                .get(prev_idx)
                .and_then(|s| s.get(max_degree))
                .ok_or_else(|| "curve segment end pole missing".to_owned())?
                .get();
            let next_start = segment_poles
                .get(run_end)
                .and_then(|s| s.first())
                .ok_or_else(|| "curve segment start pole missing".to_owned())?
                .get();
            if points_match(prev_end, next_start, tolerance) {
                run_end = run_end
                    .checked_add(1)
                    .ok_or_else(|| "curve run index overflow".to_owned())?;
            } else {
                discontinuous_joints = discontinuous_joints
                    .checked_add(1)
                    .ok_or_else(|| "curve discontinuity count overflow".to_owned())?;
                break;
            }
        }

        let _run_len = run_end
            .checked_sub(run_start)
            .ok_or_else(|| "curve run length underflow".to_owned())?;
        let mut poles = Vec::new();
        let seg_slice = segment_poles
            .get(run_start..run_end)
            .ok_or_else(|| "curve segment slice out of range".to_owned())?;
        for (offset, seg_pts) in seg_slice.iter().enumerate() {
            if offset == 0 {
                poles.extend_from_slice(seg_pts);
            } else if let Some(tail) = seg_pts.get(1..) {
                poles.extend_from_slice(tail);
            }
        }
        let run_breaks = knots
            .get(run_start..=run_end)
            .ok_or_else(|| "curve breakpoint slice out of range".to_owned())?;
        let knot_vec = KnotVector::new(clamped_bezier_knots(run_breaks, max_degree)?)
            .map_err(|err| format!("curve knot vector invalid: {err}"))?;
        let nurbs = NurbsCurve::from_checked_lanes(degree_u32, knot_vec, poles, None, false)
            .map_err(|err| format!("curve NURBS construction failed: {err}"))?;
        let first_break = *run_breaks
            .first()
            .ok_or_else(|| "curve run missing start breakpoint".to_owned())?;
        let last_break = *run_breaks
            .last()
            .ok_or_else(|| "curve run missing end breakpoint".to_owned())?;
        runs.push((nurbs, [first_break, last_break]));
        run_start = run_end;
    }

    Ok(CurveConversion {
        runs,
        discontinuous_joints,
    })
}

/// Convert an `nu x nv` tensor-product DIN 66301 `SURF` into either one
/// unified clamped `NurbsSurface` (when adjacent patches meet continuously) or
/// individual patch `NurbsSurface`s (when any patch seam is discontinuous).
pub(crate) fn surf_to_nurbs(
    u_knots: &[f64],
    v_knots: &[f64],
    nu: usize,
    nv: usize,
    patches: &[PolySurfPatch],
    scale: f64,
    tolerance: f64,
) -> Result<SurfaceConversion, String> {
    let expected_u_knots = nu
        .checked_add(1)
        .ok_or_else(|| "surface u-knot count overflow".to_owned())?;
    let expected_v_knots = nv
        .checked_add(1)
        .ok_or_else(|| "surface v-knot count overflow".to_owned())?;
    if nu == 0 || nv == 0 || u_knots.len() != expected_u_knots || v_knots.len() != expected_v_knots
    {
        return Err("surface knot count does not match patch grid".to_owned());
    }
    let expected_patches = nu
        .checked_mul(nv)
        .ok_or_else(|| "surface patch count overflow".to_owned())?;
    if patches.len() != expected_patches {
        return Err("surface patch count mismatch".to_owned());
    }
    if !u_knots.iter().all(|k| k.is_finite())
        || !v_knots.iter().all(|k| k.is_finite())
        || u_knots.windows(2).any(|p| matches!(p, [a, b] if a >= b))
        || v_knots.windows(2).any(|p| matches!(p, [a, b] if a >= b))
    {
        return Err("surface breakpoints must be finite and strictly increasing".to_owned());
    }

    let mut max_u_deg = 1_usize;
    let mut max_v_deg = 1_usize;
    for patch in patches {
        if patch.u_order == 0
            || patch.v_order == 0
            || patch.u_order > MAX_POLY_ORDER
            || patch.v_order > MAX_POLY_ORDER
        {
            return Err(format!(
                "surface patch order ({}, {}) out of range",
                patch.u_order, patch.v_order
            ));
        }
        let coeff_count = patch
            .u_order
            .checked_mul(patch.v_order)
            .ok_or_else(|| "surface patch coefficient count overflow".to_owned())?;
        if patch.x.len() != coeff_count
            || patch.y.len() != coeff_count
            || patch.z.len() != coeff_count
        {
            return Err("surface patch coefficient count mismatch".to_owned());
        }
        let u_deg = patch
            .u_order
            .checked_sub(1)
            .ok_or_else(|| "surface u order underflow".to_owned())?;
        let v_deg = patch
            .v_order
            .checked_sub(1)
            .ok_or_else(|| "surface v order underflow".to_owned())?;
        max_u_deg = max_u_deg.max(u_deg);
        max_v_deg = max_v_deg.max(v_deg);
    }

    let u_deg_u32 = u32::try_from(max_u_deg).map_err(|_| "u degree exceeds u32".to_owned())?;
    let v_deg_u32 = u32::try_from(max_v_deg).map_err(|_| "v degree exceeds u32".to_owned())?;
    // Convert every patch to a (max_u_deg + 1) x (max_v_deg + 1) Bézier grid.
    let mut patch_grids: Vec<Vec<Vec<FinitePoint3>>> = Vec::new();
    for patch in patches {
        let gx = power_to_bezier_2d(&patch.x, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let gy = power_to_bezier_2d(&patch.y, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let gz = power_to_bezier_2d(&patch.z, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let mut grid = Vec::new();
        for ((rx, ry), rz) in gx.iter().zip(&gy).zip(&gz) {
            let mut row = Vec::new();
            for ((&px, &py), &pz) in rx.iter().zip(ry).zip(rz) {
                let p = Point3::new(px * scale, py * scale, pz * scale);
                let fp = FinitePoint3::new(p)
                    .ok_or_else(|| "surface Bézier pole is non-finite".to_owned())?;
                row.push(fp);
            }
            grid.push(row);
        }
        patch_grids.push(grid);
    }

    // Check continuity across shared patch seams and assemble a unified grid.
    let u_poles = nu
        .checked_mul(max_u_deg)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "surface u pole count overflow".to_owned())?;
    let v_poles = nv
        .checked_mul(max_v_deg)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "surface v pole count overflow".to_owned())?;

    let mut unified: Vec<Vec<Option<FinitePoint3>>> = Vec::new();
    for _ in 0..u_poles {
        let mut row = Vec::new();
        for _ in 0..v_poles {
            row.push(None);
        }
        unified.push(row);
    }
    let mut discontinuous_seams = 0_usize;

    // DIN 66301 patch order: u varies fastest (`idx = jv * nu + iu`).
    for jv in 0..nv {
        for iu in 0..nu {
            let patch_idx = jv
                .checked_mul(nu)
                .and_then(|row| row.checked_add(iu))
                .ok_or_else(|| "surface patch index overflow".to_owned())?;
            let grid = patch_grids
                .get(patch_idx)
                .ok_or_else(|| "surface patch grid missing".to_owned())?;
            for (bu, row) in grid.iter().enumerate() {
                for (bv, &pt) in row.iter().enumerate() {
                    let gu = iu
                        .checked_mul(max_u_deg)
                        .and_then(|base| base.checked_add(bu))
                        .ok_or_else(|| "surface u pole index overflow".to_owned())?;
                    let gv = jv
                        .checked_mul(max_v_deg)
                        .and_then(|base| base.checked_add(bv))
                        .ok_or_else(|| "surface v pole index overflow".to_owned())?;
                    let cell = unified
                        .get_mut(gu)
                        .and_then(|r| r.get_mut(gv))
                        .ok_or_else(|| "surface unified pole index out of range".to_owned())?;
                    if let Some(existing) = *cell {
                        if !points_match(existing.get(), pt.get(), tolerance) {
                            discontinuous_seams =
                                discontinuous_seams.checked_add(1).ok_or_else(|| {
                                    "surface seam discontinuity count overflow".to_owned()
                                })?;
                        }
                    } else {
                        *cell = Some(pt);
                    }
                }
            }
        }
    }

    if discontinuous_seams == 0 {
        let mut rows = Vec::new();
        for row in unified {
            let mut out_row = Vec::new();
            for cell in row {
                let pt = cell.ok_or_else(|| "incomplete surface pole grid".to_owned())?;
                out_row.push(pt);
            }
            rows.push(out_row);
        }
        let uk = KnotVector::new(clamped_bezier_knots(u_knots, max_u_deg)?)
            .map_err(|err| format!("surface u-knot vector invalid: {err}"))?;
        let vk = KnotVector::new(clamped_bezier_knots(v_knots, max_v_deg)?)
            .map_err(|err| format!("surface v-knot vector invalid: {err}"))?;
        let surface = NurbsSurface::from_checked_lanes(
            NurbsSurfaceAxis::new(u_deg_u32, uk, false),
            NurbsSurfaceAxis::new(v_deg_u32, vk, false),
            NurbsSurfaceLanes::new(rows, None),
            false,
        )
        .map_err(|err| format!("surface NURBS construction failed: {err}"))?;
        return Ok(SurfaceConversion {
            surfaces: vec![surface],
            discontinuous_seams: 0,
        });
    }

    // Emit each patch individually when seams have positional discontinuities.
    let mut surfaces = Vec::new();
    for jv in 0..nv {
        let jv_end = jv
            .checked_add(1)
            .ok_or_else(|| "surface v breakpoint index overflow".to_owned())?;
        for iu in 0..nu {
            let iu_end = iu
                .checked_add(1)
                .ok_or_else(|| "surface u breakpoint index overflow".to_owned())?;
            let patch_idx = jv
                .checked_mul(nu)
                .and_then(|row| row.checked_add(iu))
                .ok_or_else(|| "surface patch index overflow".to_owned())?;
            let grid = patch_grids
                .get(patch_idx)
                .ok_or_else(|| "surface patch grid missing".to_owned())?
                .clone();
            let u_slice = u_knots
                .get(iu..=iu_end)
                .ok_or_else(|| "patch u-knot slice out of range".to_owned())?;
            let v_slice = v_knots
                .get(jv..=jv_end)
                .ok_or_else(|| "patch v-knot slice out of range".to_owned())?;
            let uk = KnotVector::new(clamped_bezier_knots(u_slice, max_u_deg)?)
                .map_err(|err| format!("patch u-knot vector invalid: {err}"))?;
            let vk = KnotVector::new(clamped_bezier_knots(v_slice, max_v_deg)?)
                .map_err(|err| format!("patch v-knot vector invalid: {err}"))?;
            let surface = NurbsSurface::from_checked_lanes(
                NurbsSurfaceAxis::new(u_deg_u32, uk, false),
                NurbsSurfaceAxis::new(v_deg_u32, vk, false),
                NurbsSurfaceLanes::new(grid, None),
                false,
            )
            .map_err(|err| format!("patch NURBS construction failed: {err}"))?;
            surfaces.push(surface);
        }
    }

    Ok(SurfaceConversion {
        surfaces,
        discontinuous_seams,
    })
}

/// Validate a 2D `(u, v)` piecewise polynomial `CONS` curve on surface.
pub(crate) fn validate_cons(knots: &[f64], segments: &[PolyConsSegment]) -> Result<(), String> {
    let expected_knots = segments
        .len()
        .checked_add(1)
        .ok_or_else(|| "CONS knot count overflow".to_owned())?;
    if segments.is_empty() || knots.len() != expected_knots {
        return Err("CONS knot count does not match segment count".to_owned());
    }
    if !knots.iter().all(|k| k.is_finite())
        || knots
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a >= b))
    {
        return Err("CONS breakpoints must be finite and strictly increasing".to_owned());
    }
    for seg in segments {
        if seg.order == 0 || seg.order > MAX_POLY_ORDER {
            return Err(format!("CONS segment order {} out of range", seg.order));
        }
        if seg.u.len() != seg.order || seg.v.len() != seg.order {
            return Err("CONS segment coefficient count mismatch".to_owned());
        }
        if !seg.u.iter().all(|c| c.is_finite()) || !seg.v.iter().all(|c| c.is_finite()) {
            return Err("CONS segment contains non-finite coefficients".to_owned());
        }
    }
    Ok(())
}

fn eval_horner(coeffs: &[f64], w: f64) -> f64 {
    coeffs.iter().rev().fold(0.0, |acc, &c| acc * w + c)
}

fn eval_horner_deriv_local(coeffs: &[f64], w: f64) -> f64 {
    if coeffs.len() <= 1 {
        return 0.0;
    }
    let mut acc = 0.0;
    for (idx, &c) in coeffs.iter().enumerate().rev() {
        if idx == 0 {
            break;
        }
        let degree_coeff = u32::try_from(idx).map_or(0.0, f64::from);
        acc = acc * w + degree_coeff * c;
    }
    acc
}

fn find_knot_segment(knots: &[f64], t: f64) -> Result<(usize, f64, f64, f64), String> {
    let seg_count = knots
        .len()
        .checked_sub(1)
        .ok_or_else(|| "empty knot vector".to_owned())?;
    if seg_count == 0 {
        return Err("knot vector must have at least two breakpoints".to_owned());
    }
    let first = *knots
        .first()
        .ok_or_else(|| "knot vector must have at least two breakpoints".to_owned())?;
    let last = *knots
        .get(seg_count)
        .ok_or_else(|| "knot vector end missing".to_owned())?;
    let span = (last - first).abs().max(1.0);
    if !t.is_finite() || t < first - EPS_PARAM_SNAP * span || t > last + EPS_PARAM_SNAP * span {
        return Err(format!(
            "parameter {t} outside knot domain [{first}, {last}]"
        ));
    }
    let tc = t.clamp(first, last);
    let mut seg_idx = seg_count
        .checked_sub(1)
        .ok_or_else(|| "knot segment index underflow".to_owned())?;
    for i in 0..seg_count {
        let next_i = i
            .checked_add(1)
            .ok_or_else(|| "knot index overflow".to_owned())?;
        let upper = *knots
            .get(next_i)
            .ok_or_else(|| "knot upper breakpoint missing".to_owned())?;
        if tc <= upper {
            seg_idx = i;
            break;
        }
    }
    let next_idx = seg_idx
        .checked_add(1)
        .ok_or_else(|| "knot end index overflow".to_owned())?;
    let t0 = *knots
        .get(seg_idx)
        .ok_or_else(|| "knot start breakpoint missing".to_owned())?;
    let t1 = *knots
        .get(next_idx)
        .ok_or_else(|| "knot end breakpoint missing".to_owned())?;
    let dt = t1 - t0;
    if !dt.is_finite() || dt <= 0.0 {
        return Err("degenerate knot segment".to_owned());
    }
    let w = ((tc - t0) / dt).clamp(0.0, 1.0);
    Ok((seg_idx, t0, t1, w))
}

/// Evaluate a 2D `CONS` curve and its derivative `(du/dt, dv/dt)` at global
/// parameter `t`.
pub(crate) fn eval_cons_and_deriv(
    knots: &[f64],
    segments: &[PolyConsSegment],
    t: f64,
) -> Result<([f64; 2], [f64; 2]), String> {
    let (seg_idx, t0, t1, w) = find_knot_segment(knots, t)?;
    let seg = segments
        .get(seg_idx)
        .ok_or_else(|| "CONS segment index out of range".to_owned())?;
    let dt = t1 - t0;
    let u = eval_horner(&seg.u, w);
    let v = eval_horner(&seg.v, w);
    let du = eval_horner_deriv_local(&seg.u, w) / dt;
    let dv = eval_horner_deriv_local(&seg.v, w) / dt;
    if !u.is_finite() || !v.is_finite() || !du.is_finite() || !dv.is_finite() {
        return Err("CONS evaluation produced non-finite value".to_owned());
    }
    Ok(([u, v], [du, dv]))
}

/// Evaluate a 3D `CURVE` (scaled to mm) at global parameter `param`.
pub(crate) fn eval_curve_point(
    knots: &[f64],
    segments: &[PolyCurveSegment],
    param: f64,
    scale: f64,
) -> Result<Point3, String> {
    let (seg_idx, _, _, local_w) = find_knot_segment(knots, param)?;
    let seg = segments
        .get(seg_idx)
        .ok_or_else(|| "CURVE segment index out of range".to_owned())?;
    let px = eval_horner(&seg.x, local_w) * scale;
    let py = eval_horner(&seg.y, local_w) * scale;
    let pz = eval_horner(&seg.z, local_w) * scale;
    let pt = Point3::new(px, py, pz);
    if !pt.x.is_finite() || !pt.y.is_finite() || !pt.z.is_finite() {
        return Err("CURVE evaluation produced non-finite point".to_owned());
    }
    Ok(pt)
}

fn eval_patch_value_and_partials(
    coeffs: &[f64],
    u_order: usize,
    v_order: usize,
    wu: f64,
    wv: f64,
    du: f64,
    dv: f64,
) -> Result<(f64, f64, f64), String> {
    let mut val = 0.0;
    let mut d_wu = 0.0;
    let mut d_wv = 0.0;
    let mut vp = 1.0;
    for pv in 0..v_order {
        let row_start = pv
            .checked_mul(u_order)
            .ok_or_else(|| "surface coefficient offset overflow".to_owned())?;
        let row_end = row_start
            .checked_add(u_order)
            .ok_or_else(|| "surface coefficient end overflow".to_owned())?;
        let row = coeffs
            .get(row_start..row_end)
            .ok_or_else(|| "surface coefficient slice out of range".to_owned())?;
        let row_val = eval_horner(row, wu);
        let row_du = eval_horner_deriv_local(row, wu);
        val += row_val * vp;
        d_wu += row_du * vp;
        if pv > 0 {
            let pv_prev = pv
                .checked_sub(1)
                .ok_or_else(|| "surface v power underflow".to_owned())?;
            let vp_prev = vp_pow(wv, pv_prev);
            let pv_f = u32::try_from(pv).map_or(0.0, f64::from);
            d_wv += row_val * pv_f * vp_prev;
        }
        vp *= wv;
    }
    Ok((val, d_wu / du, d_wv / dv))
}

fn vp_pow(w: f64, exp: usize) -> f64 {
    let mut acc = 1.0;
    for _ in 0..exp {
        acc *= w;
    }
    acc
}

/// Evaluate a tensor-product DIN 66301 `SURF` (scaled to mm) and its partial
/// derivatives `(S_u, S_v)` with respect to global `(u, v)`.
pub(crate) fn eval_surf_and_partials(
    surf: &SurfEvalRef<'_>,
    u_param: f64,
    v_param: f64,
) -> Result<(Point3, Vector3, Vector3), String> {
    let (iu, u0, u1, wu) = find_knot_segment(surf.u_knots, u_param)?;
    let (jv, v0, v1, wv) = find_knot_segment(surf.v_knots, v_param)?;
    let patch_idx = jv
        .checked_mul(surf.nu)
        .and_then(|row| row.checked_add(iu))
        .ok_or_else(|| "surface patch index overflow".to_owned())?;
    let patch = surf
        .patches
        .get(patch_idx)
        .ok_or_else(|| "surface patch index out of range".to_owned())?;
    let du = u1 - u0;
    let dv = v1 - v0;
    let (px, xu, xv) =
        eval_patch_value_and_partials(&patch.x, patch.u_order, patch.v_order, wu, wv, du, dv)?;
    let (py, yu, yv) =
        eval_patch_value_and_partials(&patch.y, patch.u_order, patch.v_order, wu, wv, du, dv)?;
    let (pz, zu, zv) =
        eval_patch_value_and_partials(&patch.z, patch.u_order, patch.v_order, wu, wv, du, dv)?;
    let pos = Point3::new(px * surf.scale, py * surf.scale, pz * surf.scale);
    let su = Vector3::new(xu * surf.scale, yu * surf.scale, zu * surf.scale);
    let sv = Vector3::new(xv * surf.scale, yv * surf.scale, zv * surf.scale);
    if !pos.x.is_finite()
        || !pos.y.is_finite()
        || !pos.z.is_finite()
        || !su.x.is_finite()
        || !su.y.is_finite()
        || !su.z.is_finite()
        || !sv.x.is_finite()
        || !sv.y.is_finite()
        || !sv.z.is_finite()
    {
        return Err("SURF evaluation produced non-finite value".to_owned());
    }
    Ok((pos, su, sv))
}

/// Split a 1D Bézier control sequence at `t in [0, 1]` using de Casteljau's
/// algorithm, returning `(left [0, t], right [t, 1])`.
fn de_casteljau_split_1d(coeffs: &[f64], t: f64) -> Result<(Vec<f64>, Vec<f64>), String> {
    let n = coeffs.len();
    if n == 0 {
        return Err("empty Bézier control sequence".to_owned());
    }
    let mut work = coeffs.to_vec();
    let mut left = Vec::new();
    let mut right = Vec::new();
    left.push(*work.first().ok_or_else(|| "empty work array".to_owned())?);
    let last_idx = n
        .checked_sub(1)
        .ok_or_else(|| "Bézier length underflow".to_owned())?;
    right.push(
        *work
            .get(last_idx)
            .ok_or_else(|| "Bézier end pole missing".to_owned())?,
    );
    let one_minus_t = 1.0 - t;
    for level in 1..n {
        let count = n
            .checked_sub(level)
            .ok_or_else(|| "de Casteljau level overflow".to_owned())?;
        for i in 0..count {
            let next_i = i
                .checked_add(1)
                .ok_or_else(|| "de Casteljau index overflow".to_owned())?;
            let w_next = *work
                .get(next_i)
                .ok_or_else(|| "de Casteljau next index missing".to_owned())?;
            let w_cur = work
                .get_mut(i)
                .ok_or_else(|| "de Casteljau index missing".to_owned())?;
            *w_cur = one_minus_t * *w_cur + t * w_next;
        }
        left.push(*work.first().ok_or_else(|| "empty work array".to_owned())?);
        let r_idx = count
            .checked_sub(1)
            .ok_or_else(|| "de Casteljau right index underflow".to_owned())?;
        right.push(
            *work
                .get(r_idx)
                .ok_or_else(|| "de Casteljau right pole missing".to_owned())?,
        );
    }
    right.reverse();
    Ok((left, right))
}

/// Extract the exact Bézier control sequence for sub-interval `[a, b]` inside
/// `[0, 1]` using two de Casteljau splits.
fn de_casteljau_subsegment_1d(coeffs: &[f64], a: f64, b: f64) -> Result<Vec<f64>, String> {
    let a = a.clamp(0.0, 1.0);
    let b = b.clamp(0.0, 1.0);
    if b <= a {
        return Err("degenerate Bézier sub-interval".to_owned());
    }
    let (left, a_rel) = if b < 1.0 - EPS_PARAM_SNAP {
        let (l, _) = de_casteljau_split_1d(coeffs, b)?;
        (l, (a / b).clamp(0.0, 1.0))
    } else {
        (coeffs.to_vec(), a)
    };
    if a_rel > EPS_PARAM_SNAP {
        let (_, r) = de_casteljau_split_1d(&left, a_rel)?;
        Ok(r)
    } else {
        Ok(left)
    }
}

/// Exact trimmed 2D `PcurveNurbs` for a `CONS` curve on `[t_min, t_max]`.
///
/// Validates continuity across internal segment joins and verifies every pole
/// stays inside `uv_bounds` (clamping tiny boundary noise within `uv_tol`).
pub(crate) fn cons_to_nurbs_trimmed(
    knots: &[f64],
    segments: &[PolyConsSegment],
    t_min: f64,
    t_max: f64,
    uv_bounds: [[f64; 2]; 2],
    uv_tol: f64,
) -> Result<PcurveNurbs, String> {
    validate_cons(knots, segments)?;
    if !t_min.is_finite() || !t_max.is_finite() || t_max <= t_min {
        return Err("CONS trim interval must be finite and increasing".to_owned());
    }
    let dom_lo = *knots
        .first()
        .ok_or_else(|| "CONS knot vector empty".to_owned())?;
    let dom_hi = *knots
        .get(segments.len())
        .ok_or_else(|| "CONS knot vector missing end".to_owned())?;
    let dom_span = (dom_hi - dom_lo).abs().max(1.0);
    if t_min < dom_lo - EPS_PARAM_SNAP * dom_span || t_max > dom_hi + EPS_PARAM_SNAP * dom_span {
        return Err(format!(
            "CONS trim interval [{t_min}, {t_max}] outside domain [{dom_lo}, {dom_hi}]"
        ));
    }
    let t_min = t_min.clamp(dom_lo, dom_hi);
    let t_max = t_max.clamp(dom_lo, dom_hi);
    if t_max <= t_min {
        return Err("CONS trim interval collapsed after clamping".to_owned());
    }

    let mut active_indices = Vec::new();
    let mut max_degree = 1_usize;
    for (idx, seg) in segments.iter().enumerate() {
        let next_idx = idx
            .checked_add(1)
            .ok_or_else(|| "CONS segment index overflow".to_owned())?;
        let lo = knots
            .get(idx)
            .ok_or_else(|| "CONS knot missing".to_owned())?
            .max(t_min);
        let hi = knots
            .get(next_idx)
            .ok_or_else(|| "CONS knot missing".to_owned())?
            .min(t_max);
        if hi > lo + EPS_PARAM_SNAP * dom_span {
            let deg = seg
                .order
                .checked_sub(1)
                .ok_or_else(|| "CONS segment order underflow".to_owned())?;
            max_degree = max_degree.max(deg);
            active_indices.push((idx, lo, hi));
        }
    }
    if active_indices.is_empty() {
        return Err("CONS trim interval overlaps no segments".to_owned());
    }

    let [[u_lo, u_hi], [v_lo, v_hi]] = uv_bounds;
    let clamp_uv = |u: f64, v: f64| -> Result<Point2, String> {
        if !u.is_finite() || !v.is_finite() {
            return Err("CONS Bézier pole is non-finite".to_owned());
        }
        if u < u_lo - uv_tol || u > u_hi + uv_tol || v < v_lo - uv_tol || v > v_hi + uv_tol {
            return Err(format!(
                "CONS UV ({u}, {v}) outside surface domain [{u_lo}, {u_hi}] x [{v_lo}, {v_hi}]"
            ));
        }
        let fp = FinitePoint2::new(Point2::new(u.clamp(u_lo, u_hi), v.clamp(v_lo, v_hi)))
            .ok_or_else(|| "CONS Bézier pole is non-finite".to_owned())?;
        Ok(fp.get())
    };

    let mut seg_poles: Vec<Vec<Point2>> = Vec::new();
    let mut breaks: Vec<f64> = vec![t_min];

    for (pos, &(idx, lo, hi)) in active_indices.iter().enumerate() {
        let next_idx = idx
            .checked_add(1)
            .ok_or_else(|| "CONS knot index overflow".to_owned())?;
        let k0 = *knots
            .get(idx)
            .ok_or_else(|| "CONS knot missing".to_owned())?;
        let k1 = *knots
            .get(next_idx)
            .ok_or_else(|| "CONS knot missing".to_owned())?;
        let dt = k1 - k0;
        let a = ((lo - k0) / dt).clamp(0.0, 1.0);
        let b = ((hi - k0) / dt).clamp(0.0, 1.0);
        let seg = segments
            .get(idx)
            .ok_or_else(|| "CONS segment missing".to_owned())?;
        let bu_full = power_to_bezier_1d(&seg.u, max_degree)?;
        let bv_full = power_to_bezier_1d(&seg.v, max_degree)?;
        let bu = de_casteljau_subsegment_1d(&bu_full, a, b)?;
        let bv = de_casteljau_subsegment_1d(&bv_full, a, b)?;
        let mut pts = Vec::new();
        for (&u, &v) in bu.iter().zip(&bv) {
            pts.push(clamp_uv(u, v)?);
        }
        if let Some(prev) = seg_poles.last() {
            let p_end = prev
                .get(max_degree)
                .ok_or_else(|| "CONS previous end pole missing".to_owned())?;
            let p_start = pts
                .first()
                .ok_or_else(|| "CONS segment start pole missing".to_owned())?;
            let gap = ((p_end.u - p_start.u).powi(2) + (p_end.v - p_start.v).powi(2)).sqrt();
            if gap > uv_tol.max(EPS_JOINT_BASE) {
                return Err(format!("CONS internal UV discontinuity gap {gap}"));
            }
        }
        seg_poles.push(pts);
        let end_break = if pos
            .checked_add(1)
            .is_some_and(|n| n == active_indices.len())
        {
            t_max
        } else {
            hi
        };
        breaks.push(end_break);
    }

    let mut poles = Vec::new();
    for (offset, pts) in seg_poles.iter().enumerate() {
        if offset == 0 {
            poles.extend_from_slice(pts);
        } else if let Some(tail) = pts.get(1..) {
            poles.extend_from_slice(tail);
        }
    }
    let degree_u32 = u32::try_from(max_degree).map_err(|_| "CONS degree exceeds u32".to_owned())?;
    let knot_vec = KnotVector::new(clamped_bezier_knots(&breaks, max_degree)?)
        .map_err(|err| format!("CONS knot vector invalid: {err}"))?;
    PcurveNurbs::from_checked_lanes(degree_u32, knot_vec, poles, None, false)
        .map_err(|err| format!("CONS pcurve construction failed: {err}"))
}

/// Exact trimmed 3D `NurbsCurve` for a DIN 66301 `CURVE` on `[s_min, s_max]`.
/// When `reverse` is true, the curve poles are reversed so the parameter runs
/// forward from `s_max` to `s_min` on increasing knot interval `[0, s_max - s_min]`.
pub(crate) fn curve_to_nurbs_trimmed(
    knots: &[f64],
    segments: &[PolyCurveSegment],
    s_min: f64,
    s_max: f64,
    reverse: bool,
    scale: f64,
    tolerance: f64,
) -> Result<(NurbsCurve, [f64; 2]), String> {
    let expected_knots = segments
        .len()
        .checked_add(1)
        .ok_or_else(|| "CURVE knot count overflow".to_owned())?;
    if segments.is_empty() || knots.len() != expected_knots {
        return Err("CURVE knot count does not match segment count".to_owned());
    }
    let dom_lo = *knots
        .first()
        .ok_or_else(|| "CURVE knot vector empty".to_owned())?;
    let dom_hi = *knots
        .get(segments.len())
        .ok_or_else(|| "CURVE knot vector missing end".to_owned())?;
    let dom_span = (dom_hi - dom_lo).abs().max(1.0);
    if !s_min.is_finite()
        || !s_max.is_finite()
        || s_max <= s_min
        || s_min < dom_lo - EPS_PARAM_SNAP * dom_span
        || s_max > dom_hi + EPS_PARAM_SNAP * dom_span
    {
        return Err(format!(
            "CURVE trim interval [{s_min}, {s_max}] outside domain [{dom_lo}, {dom_hi}]"
        ));
    }
    let s_min = s_min.clamp(dom_lo, dom_hi);
    let s_max = s_max.clamp(dom_lo, dom_hi);
    if s_max <= s_min {
        return Err("CURVE trim interval collapsed".to_owned());
    }

    let mut active_indices = Vec::new();
    let mut max_degree = 1_usize;
    for (idx, seg) in segments.iter().enumerate() {
        let next_idx = idx
            .checked_add(1)
            .ok_or_else(|| "CURVE segment index overflow".to_owned())?;
        let lo = knots
            .get(idx)
            .ok_or_else(|| "CURVE knot missing".to_owned())?
            .max(s_min);
        let hi = knots
            .get(next_idx)
            .ok_or_else(|| "CURVE knot missing".to_owned())?
            .min(s_max);
        if hi > lo + EPS_PARAM_SNAP * dom_span {
            let deg = seg
                .order
                .checked_sub(1)
                .ok_or_else(|| "CURVE segment order underflow".to_owned())?;
            max_degree = max_degree.max(deg);
            active_indices.push((idx, lo, hi));
        }
    }
    if active_indices.is_empty() {
        return Err("CURVE trim interval overlaps no segments".to_owned());
    }

    let mut seg_poles: Vec<Vec<FinitePoint3>> = Vec::new();
    let mut breaks: Vec<f64> = vec![0.0];

    for (pos, &(idx, lo, hi)) in active_indices.iter().enumerate() {
        let next_idx = idx
            .checked_add(1)
            .ok_or_else(|| "CURVE knot index overflow".to_owned())?;
        let k0 = *knots
            .get(idx)
            .ok_or_else(|| "CURVE knot missing".to_owned())?;
        let k1 = *knots
            .get(next_idx)
            .ok_or_else(|| "CURVE knot missing".to_owned())?;
        let dt = k1 - k0;
        let a = ((lo - k0) / dt).clamp(0.0, 1.0);
        let b = ((hi - k0) / dt).clamp(0.0, 1.0);
        let seg = segments
            .get(idx)
            .ok_or_else(|| "CURVE segment missing".to_owned())?;
        let bx_full = power_to_bezier_1d(&seg.x, max_degree)?;
        let by_full = power_to_bezier_1d(&seg.y, max_degree)?;
        let bz_full = power_to_bezier_1d(&seg.z, max_degree)?;
        let bx = de_casteljau_subsegment_1d(&bx_full, a, b)?;
        let by = de_casteljau_subsegment_1d(&by_full, a, b)?;
        let bz = de_casteljau_subsegment_1d(&bz_full, a, b)?;
        let mut pts = Vec::new();
        for ((&px, &py), &pz) in bx.iter().zip(&by).zip(&bz) {
            let fp = FinitePoint3::new(Point3::new(px * scale, py * scale, pz * scale))
                .ok_or_else(|| "CURVE Bézier pole is non-finite".to_owned())?;
            pts.push(fp);
        }
        if let Some(prev) = seg_poles.last() {
            let p_end = prev
                .get(max_degree)
                .ok_or_else(|| "CURVE previous end pole missing".to_owned())?;
            let p_start = pts
                .first()
                .ok_or_else(|| "CURVE start pole missing".to_owned())?;
            if !points_match(p_end.get(), p_start.get(), tolerance) {
                return Err("CURVE internal discontinuity in trimmed interval".to_owned());
            }
        }
        seg_poles.push(pts);
        let end_break = if pos
            .checked_add(1)
            .is_some_and(|n| n == active_indices.len())
        {
            s_max - s_min
        } else {
            hi - s_min
        };
        breaks.push(end_break);
    }

    let mut poles = Vec::new();
    for (offset, pts) in seg_poles.iter().enumerate() {
        if offset == 0 {
            poles.extend_from_slice(pts);
        } else if let Some(tail) = pts.get(1..) {
            poles.extend_from_slice(tail);
        }
    }
    let total_span = s_max - s_min;
    if reverse {
        poles.reverse();
        let mut rev_breaks = cadmpeg_ir::scalar::reflected_knots(&breaks, [0.0, total_span]);
        if let Some(first) = rev_breaks.first_mut() {
            *first = 0.0;
        }
        if let Some(last) = rev_breaks.last_mut() {
            *last = total_span;
        }
        breaks = rev_breaks;
    }
    let degree_u32 =
        u32::try_from(max_degree).map_err(|_| "CURVE degree exceeds u32".to_owned())?;
    let knot_vec = KnotVector::new(clamped_bezier_knots(&breaks, max_degree)?)
        .map_err(|err| format!("CURVE knot vector invalid: {err}"))?;
    let nurbs = NurbsCurve::from_checked_lanes(degree_u32, knot_vec, poles, None, false)
        .map_err(|err| format!("CURVE construction failed: {err}"))?;
    Ok((nurbs, [0.0, total_span]))
}

#[derive(Debug, Clone, Copy)]
struct HermiteNode {
    tau: f64,
    p: Point3,
    dp: Vector3,
}

fn eval_cubic_hermite(a: &HermiteNode, b: &HermiteNode, frac: f64) -> Point3 {
    let dt = b.tau - a.tau;
    let third = dt / 3.0;
    let p0 = a.p;
    let p1 = a.p.translated(a.dp, third);
    let p2 = b.p.translated(b.dp, -third);
    let p3 = b.p;
    let om = 1.0 - frac;
    let w0 = om * om * om;
    let w1 = 3.0 * om * om * frac;
    let w2 = 3.0 * om * frac * frac;
    let w3 = frac * frac * frac;
    Point3::new(
        w0 * p0.x + w1 * p1.x + w2 * p2.x + w3 * p3.x,
        w0 * p0.y + w1 * p1.y + w2 * p2.y + w3 * p3.y,
        w0 * p0.z + w1 * p1.z + w2 * p2.z + w3 * p3.z,
    )
}

/// Inputs describing a DIN 66301 `SURF` for composition with a `CONS` curve.
pub(crate) struct SurfEvalRef<'a> {
    pub(crate) u_knots: &'a [f64],
    pub(crate) v_knots: &'a [f64],
    pub(crate) nu: usize,
    pub(crate) nv: usize,
    pub(crate) patches: &'a [PolySurfPatch],
    pub(crate) scale: f64,
}

/// Reconstruct a 3D `NurbsCurve` matching `S(u(t), v(t))` along the directed
/// interval from `t_start` to `t_end` using adaptive cubic Hermite
/// interpolation with exact analytic chain-rule tangents.
pub(crate) fn compose_cons_on_surf_to_nurbs(
    surf: &SurfEvalRef<'_>,
    cons_knots: &[f64],
    cons_segs: &[PolyConsSegment],
    t_start: f64,
    t_end: f64,
    target_tol: f64,
    accept_tol: f64,
) -> Result<(NurbsCurve, [f64; 2]), String> {
    let total_span = (t_end - t_start).abs();
    if !total_span.is_finite() || total_span <= 0.0 {
        return Err("degenerate CONS parameter interval".to_owned());
    }
    let dir = if t_end >= t_start { 1.0 } else { -1.0 };
    let t_lo = t_start.min(t_end);
    let t_hi = t_start.max(t_end);

    let eval_node = |tau: f64| -> Result<HermiteNode, String> {
        let t = t_start + dir * tau;
        let ([u, v], [du, dv]) = eval_cons_and_deriv(cons_knots, cons_segs, t)?;
        let (p, su, sv) = eval_surf_and_partials(surf, u, v)?;
        let dp = Vector3::new(
            dir * (su.x * du + sv.x * dv),
            dir * (su.y * du + sv.y * dv),
            dir * (su.z * du + sv.z * dv),
        );
        if !dp.x.is_finite() || !dp.y.is_finite() || !dp.z.is_finite() {
            return Err("composed 3D tangent is non-finite".to_owned());
        }
        Ok(HermiteNode { tau, p, dp })
    };

    // Seed with endpoints and any interior CONS breakpoints inside (t_lo, t_hi).
    let mut seed_taus = vec![0.0];
    for &bk in cons_knots {
        if bk > t_lo + EPS_PARAM_SNAP * total_span && bk < t_hi - EPS_PARAM_SNAP * total_span {
            seed_taus.push((bk - t_start) * dir);
        }
    }
    seed_taus.push(total_span);
    seed_taus.sort_by(f64::total_cmp);
    seed_taus.dedup_by(|a, b| (*a - *b).abs() <= EPS_PARAM_SNAP * total_span);

    let mut seed_nodes = Vec::new();
    for tau in seed_taus {
        seed_nodes.push(eval_node(tau)?);
    }

    let mut out_nodes: Vec<HermiteNode> = Vec::new();
    let mut stack: Vec<(HermiteNode, u32)> = seed_nodes
        .into_iter()
        .rev()
        .map(|node| (node, 0_u32))
        .collect();
    let Some((mut start, _)) = stack.pop() else {
        return Err("empty composed node list".to_owned());
    };
    out_nodes.push(start);
    let mut max_err = 0.0_f64;

    while let Some((end, depth)) = stack.pop() {
        let mut worst_err = 0.0_f64;
        for frac in [0.25_f64, 0.5_f64, 0.75_f64] {
            let tau_mid = start.tau + (end.tau - start.tau) * frac;
            let approx = eval_cubic_hermite(&start, &end, frac);
            let exact = eval_node(tau_mid)?.p;
            let err = approx.distance(exact);
            if err > worst_err {
                worst_err = err;
            }
        }
        let room = out_nodes
            .len()
            .checked_add(stack.len())
            .and_then(|n| n.checked_add(1))
            .is_some_and(|n| n < MAX_COMPOSE_NODES);
        if worst_err > target_tol && depth < MAX_COMPOSE_DEPTH && room {
            let next_depth = depth
                .checked_add(1)
                .ok_or_else(|| "compose recursion depth overflow".to_owned())?;
            let mid = eval_node(start.tau.midpoint(end.tau))?;
            stack.push((end, next_depth));
            stack.push((mid, next_depth));
        } else {
            if worst_err > max_err {
                max_err = worst_err;
            }
            out_nodes.push(end);
            start = end;
        }
    }

    if max_err > accept_tol {
        return Err(format!(
            "composed 3D edge curve deviation {max_err} exceeds tolerance {accept_tol}"
        ));
    }
    let span_count = out_nodes
        .len()
        .checked_sub(1)
        .ok_or_else(|| "composed curve has too few nodes".to_owned())?;
    if span_count == 0 {
        return Err("composed curve has zero spans".to_owned());
    }

    let mut poles: Vec<FinitePoint3> = Vec::new();
    let mut knot_vals: Vec<f64> = Vec::new();
    let first_node = out_nodes
        .first()
        .ok_or_else(|| "composed curve missing start node".to_owned())?;
    let first_p = FinitePoint3::new(first_node.p)
        .ok_or_else(|| "composed curve start pole is non-finite".to_owned())?;
    poles.push(first_p);
    for _ in 0..4 {
        knot_vals.push(0.0);
    }
    for (idx, pair) in out_nodes.windows(2).enumerate() {
        let [a, b] = pair else {
            continue;
        };
        let third = (b.tau - a.tau) / 3.0;
        let p1 = FinitePoint3::new(a.p.translated(a.dp, third))
            .ok_or_else(|| "composed curve pole is non-finite".to_owned())?;
        let p2 = FinitePoint3::new(b.p.translated(b.dp, -third))
            .ok_or_else(|| "composed curve pole is non-finite".to_owned())?;
        let p3 =
            FinitePoint3::new(b.p).ok_or_else(|| "composed curve pole is non-finite".to_owned())?;
        poles.push(p1);
        poles.push(p2);
        poles.push(p3);
        let is_last = idx.checked_add(1).is_some_and(|n| n == span_count);
        if is_last {
            for _ in 0..4 {
                knot_vals.push(total_span);
            }
        } else {
            for _ in 0..3 {
                knot_vals.push(b.tau);
            }
        }
    }

    let knot_vec = KnotVector::new(knot_vals)
        .map_err(|err| format!("composed curve knot vector invalid: {err}"))?;
    let nurbs = NurbsCurve::from_checked_lanes(3, knot_vec, poles, None, false)
        .map_err(|err| format!("composed curve NURBS construction failed: {err}"))?;
    Ok((nurbs, [0.0, total_span]))
}

#[cfg(test)]
mod tests {
    use super::{
        curve_to_nurbs, power_to_bezier_1d, surf_to_nurbs, PolyCurveSegment, PolySurfPatch,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::eval::decode::{nurbs_curve_point_at, nurbs_surface_point};

    fn eval_horner(coeffs: &[f64], w: f64) -> f64 {
        coeffs.iter().rev().fold(0.0, |acc, &c| acc * w + c)
    }

    fn eval_power_surf(coeffs: &[f64], u_order: usize, v_order: usize, wu: f64, wv: f64) -> f64 {
        let mut total = 0.0;
        let mut vp = 1.0;
        for pv in 0..v_order {
            let mut up = 1.0;
            for pu in 0..u_order {
                total += coeffs[pv * u_order + pu] * up * vp;
                up *= wu;
            }
            vp *= wv;
        }
        total
    }

    #[test]
    fn cubic_power_to_bezier_matches_exact_formula() {
        let b = power_to_bezier_1d(&[1.0, 3.0, 6.0, 2.0], 3).expect("convert");
        assert!((b[0] - 1.0).abs() < 1.0e-12);
        assert!((b[1] - 2.0).abs() < 1.0e-12);
        assert!((b[2] - 5.0).abs() < 1.0e-12);
        assert!((b[3] - 12.0).abs() < 1.0e-12);
        assert!(power_to_bezier_1d(&[1.0], super::MAX_POLY_ORDER + 1).is_err());
    }

    #[test]
    fn multi_segment_heterogeneous_curve_evaluates_identically_to_power_basis() {
        // Segment 0 on [0.0, 2.0]: quadratic x=1+2w+w^2, y=3w, z=0.5w^2
        // Segment 1 on [2.0, 5.0]: cubic starting at (4, 3, 0.5)
        let seg0 = PolyCurveSegment {
            order: 3,
            x: vec![1.0, 2.0, 1.0],
            y: vec![0.0, 3.0, 0.0],
            z: vec![0.0, 0.0, 0.5],
        };
        let seg1 = PolyCurveSegment {
            order: 4,
            x: vec![4.0, 3.0, -1.0, 0.5],
            y: vec![3.0, 2.0, 1.0, -0.25],
            z: vec![0.5, 1.0, 0.0, 0.25],
        };
        let conv = curve_to_nurbs(&[0.0, 2.0, 5.0], &[seg0.clone(), seg1.clone()], 1.0, 1.0e-6)
            .expect("convert");
        assert_eq!(conv.discontinuous_joints, 0);
        assert_eq!(conv.runs.len(), 1);
        let (nurbs, range) = &conv.runs[0];
        assert_eq!(*range, [0.0, 5.0]);
        assert_eq!(nurbs.degree(), 3);

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");

        for step in 0..=10 {
            let w = f64::from(step) / 10.0;
            let t0 = 2.0 * w;
            let pt0 = nurbs_curve_point_at(&ctx, nurbs, t0).expect("eval");
            assert!((pt0.get().x - eval_horner(&seg0.x, w)).abs() < 1.0e-11);
            assert!((pt0.get().y - eval_horner(&seg0.y, w)).abs() < 1.0e-11);
            assert!((pt0.get().z - eval_horner(&seg0.z, w)).abs() < 1.0e-11);

            let t1 = 2.0 + 3.0 * w;
            let pt1 = nurbs_curve_point_at(&ctx, nurbs, t1).expect("eval");
            assert!((pt1.get().x - eval_horner(&seg1.x, w)).abs() < 1.0e-11);
            assert!((pt1.get().y - eval_horner(&seg1.y, w)).abs() < 1.0e-11);
            assert!((pt1.get().z - eval_horner(&seg1.z, w)).abs() < 1.0e-11);
        }
    }

    #[test]
    fn tensor_product_surface_evaluates_identically_to_power_basis() {
        // 2x1 continuous bicubic/biquadratic patches on u in [0, 1, 2], v in [0, 1]
        // Patch 0: x = 10*wu, y = 20*wv, z = wu^2 + 2*wv - wu*wv
        let p0 = PolySurfPatch {
            u_order: 3,
            v_order: 2,
            x: vec![0.0, 10.0, 0.0, 0.0, 0.0, 0.0],
            y: vec![0.0, 0.0, 0.0, 20.0, 0.0, 0.0],
            z: vec![0.0, 0.0, 1.0, 2.0, -1.0, 0.0],
        };
        // At wu=1 of p0: x=10, y=20*wv, z=1 + wv
        // Patch 1: x = 10 + 10*wu, y = 20*wv, z = (1 + wv) + 0.5*wu*(1 - wv)
        let p1 = PolySurfPatch {
            u_order: 2,
            v_order: 2,
            x: vec![10.0, 10.0, 0.0, 0.0],
            y: vec![0.0, 0.0, 20.0, 0.0],
            z: vec![1.0, 0.5, 1.0, -0.5],
        };
        let conv = surf_to_nurbs(
            &[0.0, 1.0, 2.0],
            &[0.0, 1.0],
            2,
            1,
            &[p0.clone(), p1.clone()],
            1.0,
            1.0e-6,
        )
        .expect("convert");
        assert_eq!(conv.discontinuous_seams, 0);
        assert_eq!(conv.surfaces.len(), 1);
        let surf = &conv.surfaces[0];

        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(b"vda", &arena, &DecodePolicy::default()).expect("ctx");

        for iu in 0..=5 {
            for iv in 0..=5 {
                let wu = f64::from(iu) / 5.0;
                let wv = f64::from(iv) / 5.0;
                let pt0 = nurbs_surface_point(&ctx, surf, wu, wv).expect("eval");
                assert!((pt0.get().x - eval_power_surf(&p0.x, 3, 2, wu, wv)).abs() < 1.0e-11);
                assert!((pt0.get().y - eval_power_surf(&p0.y, 3, 2, wu, wv)).abs() < 1.0e-11);
                assert!((pt0.get().z - eval_power_surf(&p0.z, 3, 2, wu, wv)).abs() < 1.0e-11);

                let pt1 = nurbs_surface_point(&ctx, surf, 1.0 + wu, wv).expect("eval");
                assert!((pt1.get().x - eval_power_surf(&p1.x, 2, 2, wu, wv)).abs() < 1.0e-11);
                assert!((pt1.get().y - eval_power_surf(&p1.y, 2, 2, wu, wv)).abs() < 1.0e-11);
                assert!((pt1.get().z - eval_power_surf(&p1.z, 2, 2, wu, wv)).abs() < 1.0e-11);
            }
        }
    }
}
