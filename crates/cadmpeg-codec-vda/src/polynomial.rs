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

use cadmpeg_ir::geometry::nurbs::{
    KnotVector, NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

/// Maximum polynomial order (`degree + 1`) admitted by the binomial table.
/// `C(32, 16) = 601_080_390 <= u32::MAX`, so every coefficient is exact in
/// `u32` and converts losslessly into `f64`.
// resource-cap: MAX_POLY_ORDER = 1
pub(crate) const MAX_POLY_ORDER: usize = 32;

const EPS_JOINT_BASE: f64 = 1.0e-5;
const EPS_JOINT_RELATIVE: f64 = 1.0e-9;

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
    let rows = max_n
        .checked_add(1)
        .ok_or_else(|| "binomial table size overflow".to_owned())?;
    let mut table: Vec<Vec<u32>> = Vec::with_capacity(rows);
    for n in 0..=max_n {
        let width = n
            .checked_add(1)
            .ok_or_else(|| "binomial row size overflow".to_owned())?;
        let mut row = Vec::with_capacity(width);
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
    let out_len = target_degree
        .checked_add(1)
        .ok_or_else(|| "Bézier coefficient count overflow".to_owned())?;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..=target_degree {
        let take_len = i
            .checked_add(1)
            .ok_or_else(|| "Bézier summation bound overflow".to_owned())?;
        let mut sum = 0.0;
        for (j, &a_j) in coeffs.iter().enumerate().take(take_len) {
            let num = f64::from(binom[i][j]);
            let den = f64::from(binom[target_degree][j]);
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

    let u_len = target_u_deg
        .checked_add(1)
        .ok_or_else(|| "surface u Bézier count overflow".to_owned())?;
    let v_len = target_v_deg
        .checked_add(1)
        .ok_or_else(|| "surface v Bézier count overflow".to_owned())?;

    // Step 1: convert along u for each Bézier index `bu` and stored v power `pv`.
    let v_limit = v_order.min(v_len);
    let mut u_stage: Vec<Vec<f64>> = Vec::with_capacity(u_len);
    for bu in 0..=target_u_deg {
        let mut row = Vec::with_capacity(v_len);
        let u_limit = bu
            .checked_add(1)
            .ok_or_else(|| "surface u limit overflow".to_owned())?
            .min(u_order);
        for pv in 0..v_limit {
            let row_start = pv
                .checked_mul(u_order)
                .ok_or_else(|| "surface coefficient offset overflow".to_owned())?;
            let mut sum = 0.0;
            for (pu, &num) in binom_u[bu].iter().enumerate().take(u_limit) {
                let idx = row_start
                    .checked_add(pu)
                    .ok_or_else(|| "surface coefficient index overflow".to_owned())?;
                let &a = coeffs
                    .get(idx)
                    .ok_or_else(|| "surface coefficient index out of range".to_owned())?;
                let ratio = f64::from(num) / f64::from(binom_u[target_u_deg][pu]);
                sum += ratio * a;
            }
            row.push(sum);
        }
        row.resize(v_len, 0.0);
        u_stage.push(row);
    }

    // Step 2: convert along v for each Bézier index `bu`.
    let mut out = Vec::with_capacity(u_len);
    for u_row in &u_stage {
        let mut row = Vec::with_capacity(v_len);
        for bv in 0..=target_v_deg {
            let mut sum = 0.0;
            let pv_limit = bv
                .checked_add(1)
                .ok_or_else(|| "surface v limit overflow".to_owned())?
                .min(v_order);
            for (pv, &val) in u_row.iter().enumerate().take(pv_limit) {
                let ratio = f64::from(binom_v[bv][pv]) / f64::from(binom_v[target_v_deg][pv]);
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
    let capacity = seg_count
        .checked_mul(degree)
        .and_then(|n| n.checked_add(degree))
        .and_then(|n| n.checked_add(2))
        .ok_or_else(|| "Bézier knot vector length overflow".to_owned())?;
    let mut knots = Vec::with_capacity(capacity);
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
    if !knots.iter().all(|k| k.is_finite()) || knots.windows(2).any(|pair| pair[0] >= pair[1]) {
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
    let poles_per_seg = max_degree
        .checked_add(1)
        .ok_or_else(|| "curve pole count overflow".to_owned())?;

    let mut segment_poles: Vec<Vec<FinitePoint3>> = Vec::with_capacity(segments.len());
    for seg in segments {
        let bx = power_to_bezier_1d(&seg.x, max_degree)?;
        let by = power_to_bezier_1d(&seg.y, max_degree)?;
        let bz = power_to_bezier_1d(&seg.z, max_degree)?;
        let mut pts = Vec::with_capacity(poles_per_seg);
        for i in 0..=max_degree {
            let p = Point3::new(bx[i] * scale, by[i] * scale, bz[i] * scale);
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
            let prev_end = segment_poles[prev_idx][max_degree].get();
            let next_start = segment_poles[run_end][0].get();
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

        let run_len = run_end
            .checked_sub(run_start)
            .ok_or_else(|| "curve run length underflow".to_owned())?;
        let poles_cap = run_len
            .checked_mul(max_degree)
            .and_then(|n| n.checked_add(1))
            .ok_or_else(|| "curve pole buffer overflow".to_owned())?;
        let mut poles = Vec::with_capacity(poles_cap);
        for (offset, seg_pts) in segment_poles[run_start..run_end].iter().enumerate() {
            if offset == 0 {
                poles.extend_from_slice(seg_pts);
            } else {
                poles.extend_from_slice(&seg_pts[1..]);
            }
        }
        let run_breaks = &knots[run_start..=run_end];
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
        || u_knots.windows(2).any(|p| p[0] >= p[1])
        || v_knots.windows(2).any(|p| p[0] >= p[1])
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
    let u_grid_len = max_u_deg
        .checked_add(1)
        .ok_or_else(|| "surface u grid count overflow".to_owned())?;
    let v_grid_len = max_v_deg
        .checked_add(1)
        .ok_or_else(|| "surface v grid count overflow".to_owned())?;

    // Convert every patch to a (max_u_deg + 1) x (max_v_deg + 1) Bézier grid.
    let mut patch_grids: Vec<Vec<Vec<FinitePoint3>>> = Vec::with_capacity(patches.len());
    for patch in patches {
        let gx = power_to_bezier_2d(&patch.x, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let gy = power_to_bezier_2d(&patch.y, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let gz = power_to_bezier_2d(&patch.z, patch.u_order, patch.v_order, max_u_deg, max_v_deg)?;
        let mut grid = Vec::with_capacity(u_grid_len);
        for bu in 0..=max_u_deg {
            let mut row = Vec::with_capacity(v_grid_len);
            for bv in 0..=max_v_deg {
                let p = Point3::new(gx[bu][bv] * scale, gy[bu][bv] * scale, gz[bu][bv] * scale);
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

    let mut unified: Vec<Vec<Option<FinitePoint3>>> = Vec::with_capacity(u_poles);
    for _ in 0..u_poles {
        let mut row = Vec::with_capacity(v_poles);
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
            let grid = &patch_grids[patch_idx];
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
                    if let Some(existing) = unified[gu][gv] {
                        if !points_match(existing.get(), pt.get(), tolerance) {
                            discontinuous_seams =
                                discontinuous_seams.checked_add(1).ok_or_else(|| {
                                    "surface seam discontinuity count overflow".to_owned()
                                })?;
                        }
                    } else {
                        unified[gu][gv] = Some(pt);
                    }
                }
            }
        }
    }

    if discontinuous_seams == 0 {
        let mut rows = Vec::with_capacity(u_poles);
        for row in unified {
            let mut out_row = Vec::with_capacity(v_poles);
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
    let mut surfaces = Vec::with_capacity(patches.len());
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
            let grid = patch_grids[patch_idx].clone();
            let uk = KnotVector::new(clamped_bezier_knots(&u_knots[iu..=iu_end], max_u_deg)?)
                .map_err(|err| format!("patch u-knot vector invalid: {err}"))?;
            let vk = KnotVector::new(clamped_bezier_knots(&v_knots[jv..=jv_end], max_v_deg)?)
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
    if !knots.iter().all(|k| k.is_finite()) || knots.windows(2).any(|pair| pair[0] >= pair[1]) {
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
