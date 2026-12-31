// SPDX-License-Identifier: Apache-2.0
//! Shared NURBS/B-spline evaluation helpers and 3D curve metadata for
//! `IFCADVANCEDBREP` and procedural `Pcurve` generation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::nurbs::{nurbs_domain_knots, KnotVector, NurbsCurve, NurbsSurface};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;

use crate::geom_math::{cartesian_point_3d, Vec3};
use crate::parse::{EntityGraph, EntityRecord, IfcValue};

// resource-cap: MAX_NURBS_POLES = 2
pub(crate) const MAX_NURBS_POLES: usize = 100_000;

// resource-cap: MAX_BSPLINE_DEGREE = 1
const MAX_BSPLINE_DEGREE: usize = 32;

const MIN_BASIS_DENOM: f64 = 1e-18;
const MIN_RATIONAL_WEIGHT_DENOM: f64 = 1e-18;

#[derive(Debug, Clone)]
pub(crate) enum CurveMeta {
    Line {
        origin: Vec3,
        unit_dir: Vec3,
    },
    Circle {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        radius: f64,
    },
    Ellipse {
        center: Vec3,
        x_axis: Vec3,
        y_axis: Vec3,
        rx: f64,
        ry: f64,
    },
    Nurbs(NurbsCurve),
}

pub(crate) fn expand_knots(
    multiplicities: &[IfcValue],
    distinct: &[IfcValue],
    expected: usize,
) -> Result<KnotVector, String> {
    if multiplicities.len() != distinct.len() {
        return Err("knot multiplicities and distinct knots length mismatch".to_owned());
    }
    let mut knots = Vec::new();
    for (mult_val, knot_val) in multiplicities.iter().zip(distinct) {
        let count_raw = mult_val
            .as_int()
            .ok_or_else(|| "knot multiplicity is not an integer".to_owned())?;
        let count =
            usize::try_from(count_raw).map_err(|_| "invalid knot multiplicity".to_owned())?;
        let knot = knot_val
            .as_number()
            .and_then(FiniteReal::new)
            .ok_or_else(|| "knot value is not finite".to_owned())?;
        if count == 0
            || knots
                .len()
                .checked_add(count)
                .is_none_or(|len| len > expected)
        {
            return Err("expanded knot count invalid".to_owned());
        }
        knots.extend(std::iter::repeat_with(|| knot.get()).take(count));
    }
    if knots.len() != expected {
        return Err(format!(
            "expanded knot count {} does not match expected {expected}",
            knots.len()
        ));
    }
    KnotVector::new(knots).map_err(|e| e.to_string())
}

pub(crate) fn decode_ifc_nurbs_curve(
    graph: &EntityGraph,
    rec: &EntityRecord,
    length_to_mm: f64,
) -> Result<NurbsCurve, String> {
    let degree_raw = rec
        .arg(0)
        .and_then(IfcValue::as_int)
        .ok_or_else(|| "missing Degree".to_owned())?;
    let degree = u32::try_from(degree_raw).map_err(|_| "invalid Degree".to_owned())?;
    let cp_refs = rec
        .list_arg(1)
        .ok_or_else(|| "missing ControlPointsList".to_owned())?;
    if cp_refs.is_empty() || cp_refs.len() > MAX_NURBS_POLES {
        return Err("invalid ControlPointsList count".to_owned());
    }
    let mut control_points = Vec::with_capacity(cp_refs.len());
    for entry in cp_refs {
        let pid = entry
            .as_ref_id()
            .ok_or_else(|| "control point is not a reference".to_owned())?;
        let p = cartesian_point_3d(graph, pid, length_to_mm)
            .ok_or_else(|| format!("control point #{pid} invalid"))?;
        control_points.push(Point3::new(p[0], p[1], p[2]));
    }
    let expected = control_points
        .len()
        .checked_add(usize::try_from(degree).map_err(|_| "degree overflow".to_owned())?)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| "knot count overflow".to_owned())?;
    let mults = rec
        .list_arg(5)
        .ok_or_else(|| "missing KnotMultiplicities".to_owned())?;
    let knots_raw = rec.list_arg(6).ok_or_else(|| "missing Knots".to_owned())?;
    let knots = expand_knots(mults, knots_raw, expected)?;
    let weights = if rec.type_name == "IFCRATIONALBSPLINECURVEWITHKNOTS" {
        let w_list = rec
            .list_arg(8)
            .ok_or_else(|| "missing WeightsData".to_owned())?;
        if w_list.len() != control_points.len() {
            return Err("WeightsData length mismatch".to_owned());
        }
        let mut ws = Vec::with_capacity(w_list.len());
        for wval in w_list {
            let w = wval
                .as_number()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| "invalid NURBS curve weight".to_owned())?;
            ws.push(w);
        }
        Some(ws)
    } else {
        None
    };

    NurbsCurve::from_lanes(degree, knots, control_points, weights, false).map_err(|e| e.to_string())
}

pub(crate) fn nurbs_curve_domain(curve: &NurbsCurve) -> Option<[f64; 2]> {
    nurbs_domain_knots(
        curve.degree(),
        curve.knots().as_slice(),
        curve.pole_rows().count(),
    )
}

pub(crate) fn find_knot_span(
    knots: &[f64],
    degree: usize,
    pole_count: usize,
    t: f64,
) -> Option<usize> {
    if pole_count <= degree || knots.len() < pole_count.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    let last = pole_count.checked_sub(1)?;
    if t >= knots[pole_count] {
        return Some(last);
    }
    if t <= knots[degree] {
        return Some(degree);
    }
    let mut lo = degree;
    let mut hi = pole_count;
    while lo.checked_add(1)? < hi {
        let mid = lo.checked_add(hi)?.checked_div(2)?;
        if t < knots[mid] {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(lo)
}

pub(crate) fn bspline_basis(
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
) -> Option<[f64; MAX_BSPLINE_DEGREE + 1]> {
    if degree > MAX_BSPLINE_DEGREE {
        return None;
    }
    let mut basis = [0.0; MAX_BSPLINE_DEGREE + 1];
    basis[0] = 1.0;
    let mut left = [0.0; MAX_BSPLINE_DEGREE + 1];
    let mut right = [0.0; MAX_BSPLINE_DEGREE + 1];
    for j in 1..=degree {
        left[j] = t - knots[span.checked_add(1)?.checked_sub(j)?];
        right[j] = knots[span.checked_add(j)?] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let r_next = r.checked_add(1)?;
            let denom = right[r_next] + left[j.checked_sub(r)?];
            let temp = if denom.abs() > MIN_BASIS_DENOM {
                basis[r] / denom
            } else {
                0.0
            };
            basis[r] = saved + right[r_next] * temp;
            saved = left[j.checked_sub(r)?] * temp;
        }
        basis[j] = saved;
    }
    Some(basis)
}

pub(crate) fn eval_nurbs_curve_3d(curve: &NurbsCurve, t: f64) -> Option<Vec3> {
    let degree = usize::try_from(curve.degree()).ok()?;
    let poles = curve.pole_rows();
    let count = poles.count();
    let knots = curve.knots().as_slice();
    let span = find_knot_span(knots, degree, count, t)?;
    let basis = bspline_basis(knots, degree, span, t)?;
    let weights = poles.weights();
    let pole_pts = poles.raw_points();
    let mut num = [0.0, 0.0, 0.0];
    let mut den = 0.0;
    for (j, &nj) in basis.iter().take(degree.checked_add(1)?).enumerate() {
        let idx = span.checked_sub(degree)?.checked_add(j)?;
        let pt = pole_pts.get(idx)?;
        let w = weights
            .as_ref()
            .and_then(|ws| ws.get(idx))
            .copied()
            .unwrap_or(1.0);
        let coeff = nj * w;
        num[0] += coeff * pt.x;
        num[1] += coeff * pt.y;
        num[2] += coeff * pt.z;
        den += coeff;
    }
    if !den.is_finite() || den.abs() <= MIN_RATIONAL_WEIGHT_DENOM {
        return None;
    }
    let out = [num[0] / den, num[1] / den, num[2] / den];
    (out[0].is_finite() && out[1].is_finite() && out[2].is_finite()).then_some(out)
}

pub(crate) fn eval_nurbs_surface_3d(surface: &NurbsSurface, u: f64, v: f64) -> Option<Vec3> {
    let du = usize::try_from(surface.u_degree()).ok()?;
    let dv = usize::try_from(surface.v_degree()).ok()?;
    let grid = surface.pole_grid();
    let nu = grid.u_count();
    let nv = grid.v_count();
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let us = find_knot_span(u_knots, du, nu, u)?;
    let vs = find_knot_span(v_knots, dv, nv, v)?;
    let bu = bspline_basis(u_knots, du, us, u)?;
    let bv = bspline_basis(v_knots, dv, vs, v)?;
    let weights = surface.pole_weights();
    let mut num = [0.0, 0.0, 0.0];
    let mut den = 0.0;
    for (i, &ui) in bu.iter().take(du.checked_add(1)?).enumerate() {
        let pi = us.checked_sub(du)?.checked_add(i)?;
        for (j, &vj) in bv.iter().take(dv.checked_add(1)?).enumerate() {
            let pj = vs.checked_sub(dv)?.checked_add(j)?;
            let pt = surface.pole(pi, pj)?.get();
            let w_idx = pi.checked_mul(nv)?.checked_add(pj)?;
            let w = weights
                .as_ref()
                .and_then(|ws| ws.get(w_idx))
                .map_or(1.0, |r| r.get());
            let coeff = ui * vj * w;
            num[0] += coeff * pt.x;
            num[1] += coeff * pt.y;
            num[2] += coeff * pt.z;
            den += coeff;
        }
    }
    if !den.is_finite() || den.abs() <= MIN_RATIONAL_WEIGHT_DENOM {
        return None;
    }
    let out = [num[0] / den, num[1] / den, num[2] / den];
    (out[0].is_finite() && out[1].is_finite() && out[2].is_finite()).then_some(out)
}
