// SPDX-License-Identifier: Apache-2.0
//! Fluxes of a face region for volume, centroid, closure and area centroid.
//!
//! With `N = S_u × S_v` and `d = P − P_ref`, a face contributes the surface
//! integrals of `d·N / 3` (volume), `d_i² N_i / 2` (first moments), `N_i`
//! (closure), `d_i³ N_i / 3` and `d_i² d_j N_i / 2` (second moments `∫ d_i²`
//! and `∫ d_i d_j` of the volume) and `d_i |N|` (area moments). Each is `∮ F du` by Green's
//! theorem with the inner integral `F(u, v) = −∫_{v₀}^{v} f(u, s) ds` from
//! the region's base `v₀`, or `∮ G dv` with `G(u, v) = ∫_{u₀}^{u} f(s, v) ds`
//! from the domain's lower `u₀` on a chart whose inner integrals run along
//! `u`, plus the whole domain when the region reaches
//! the domain's natural edges. A body sums its faces' fluxes with the sign
//! of each face's oriented normal reading.

use std::f64::consts::TAU;

use cadmpeg_ir::math::period::nearest_lift;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::ahead::integrate_piece;
use crate::boundary::piece::{Piece, Sample};
use crate::boundary::ResolvedLoop;
use crate::canonical::column::{Column, SpanBasis};
use crate::canonical::surface::{Chart, Partials, PlaneChart};
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::quadrature::{
    compensated, gauss_kronrod_nodes, integrate_panels, integrate_point, nodes_gk7,
    sample_in_order, RuleSpec, Target, GK15, GK7, NODES, NODES_GK7, NODE_ORDER,
};
use crate::reason::UnavailableReason;
use crate::region::{LoopCut, Region, RegionPart};

pub(crate) const FLUX: usize = 16;

const TRACKED: usize = 2 * FLUX;

const VOLUME: usize = 0;

const MOMENTS: usize = 1;

const CLOSURE: usize = 4;

const SECOND_MOMENTS: usize = 7;

const AREA_MOMENTS: usize = 13;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Flux {
    pub(crate) value: [f64; FLUX],
    pub(crate) error: [f64; FLUX],
}

impl Flux {
    pub(crate) const ZERO: Self = Self {
        value: [0.0; FLUX],
        error: [0.0; FLUX],
    };

    pub(crate) fn add(self, other: Self, factor: f64) -> Self {
        Self {
            value: std::array::from_fn(|k| self.value[k] + factor * other.value[k]),
            error: std::array::from_fn(|k| self.error[k] + other.error[k]),
        }
    }

    pub(crate) fn add_oriented(self, other: Self, sigma: f64) -> Self {
        Self {
            value: std::array::from_fn(|k| {
                let factor = if k < AREA_MOMENTS { sigma } else { 1.0 };
                self.value[k] + factor * other.value[k]
            }),
            error: std::array::from_fn(|k| self.error[k] + other.error[k]),
        }
    }

    pub(crate) const fn volume(&self) -> f64 {
        self.value[VOLUME]
    }

    pub(crate) fn moment(&self) -> [f64; 3] {
        std::array::from_fn(|axis| self.value[MOMENTS + axis])
    }

    pub(crate) fn closure(&self) -> [f64; 3] {
        std::array::from_fn(|axis| self.value[CLOSURE + axis])
    }

    pub(crate) fn area_moment(&self) -> [f64; 3] {
        std::array::from_fn(|axis| self.value[AREA_MOMENTS + axis])
    }

    pub(crate) const fn volume_error(&self) -> f64 {
        self.error[VOLUME]
    }

    pub(crate) fn moment_error(&self) -> f64 {
        largest(self.triple_error(MOMENTS))
    }

    pub(crate) fn closure_error(&self) -> f64 {
        self.triple_error(CLOSURE).iter().sum()
    }

    pub(crate) fn area_moment_error(&self) -> f64 {
        largest(self.triple_error(AREA_MOMENTS))
    }

    fn triple_error(&self, first: usize) -> [f64; 3] {
        std::array::from_fn(|axis| self.error[first + axis])
    }

    pub(crate) fn second_moments(&self) -> ([f64; 6], [f64; 6]) {
        (
            std::array::from_fn(|k| self.value[SECOND_MOMENTS + k]),
            std::array::from_fn(|k| self.error[SECOND_MOMENTS + k]),
        )
    }

    pub(crate) fn moment_errors(&self) -> [f64; 3] {
        self.triple_error(MOMENTS)
    }
}

fn largest(values: [f64; 3]) -> f64 {
    values.into_iter().fold(0.0, f64::max)
}

fn density(partials: &Partials, origin: Point3) -> [f64; FLUX] {
    let normal = partials.du.cross(partials.dv);
    let d = partials.point.vector_from(origin);
    let magnitude = normal.norm();
    [
        d.dot(normal) / 3.0,
        d.x * d.x * normal.x / 2.0,
        d.y * d.y * normal.y / 2.0,
        d.z * d.z * normal.z / 2.0,
        normal.x,
        normal.y,
        normal.z,
        d.x * d.x * d.x * normal.x / 3.0,
        d.y * d.y * d.y * normal.y / 3.0,
        d.z * d.z * d.z * normal.z / 3.0,
        d.x * d.x * d.y * normal.x / 2.0,
        d.y * d.y * d.z * normal.y / 2.0,
        d.z * d.z * d.x * normal.z / 2.0,
        d.x * magnitude,
        d.y * magnitude,
        d.z * magnitude,
    ]
}

fn scales(scale: f64, reach: f64) -> [f64; TRACKED] {
    let distance = reach.max(scale);
    std::array::from_fn(|k| scale * scale * distance.powi(DISTANCE_POWERS[k % FLUX]))
}

const DISTANCE_POWERS: [i32; FLUX] = [1, 2, 2, 2, 0, 0, 0, 3, 3, 3, 3, 3, 3, 1, 1, 1];

pub(crate) const MEASURE_COMPONENTS: [bool; FLUX] = {
    let mut active = [true; FLUX];
    let mut k = SECOND_MOMENTS;
    while k < AREA_MOMENTS {
        active[k] = false;
        k += 1;
    }
    active
};

pub(crate) const SOLID_COMPONENTS: [bool; FLUX] = {
    let mut active = MEASURE_COMPONENTS;
    active[AREA_MOMENTS] = false;
    active[AREA_MOMENTS + 1] = false;
    active[AREA_MOMENTS + 2] = false;
    active
};

pub(crate) const ORIENTATION_COMPONENTS: [bool; FLUX] = {
    let mut active = [false; FLUX];
    active[VOLUME] = true;
    let mut k = CLOSURE;
    while k < CLOSURE + 3 {
        active[k] = true;
        k += 1;
    }
    active
};

pub(crate) fn plane_orientation_flux(
    plane: &PlaneChart,
    origin: Point3,
    area: f64,
    area_error: f64,
) -> Flux {
    let normal = plane.eu.cross(plane.ev);
    let height = plane.origin.vector_from(origin).dot(normal);
    let mut flux = Flux::ZERO;
    flux.value[VOLUME] = height * area / 3.0;
    flux.error[VOLUME] = height.abs() * area_error / 3.0;
    for (axis, component) in [normal.x, normal.y, normal.z].into_iter().enumerate() {
        flux.value[CLOSURE + axis] = component * area;
        flux.error[CLOSURE + axis] = component.abs() * area_error;
    }
    flux
}

pub(crate) fn triangle_flux(corners: [Point3; 3], origin: Point3) -> ([f64; FLUX], [f64; FLUX]) {
    let d = corners.map(|corner| corner.vector_from(origin));
    let normal = corners[1]
        .vector_from(corners[0])
        .cross(corners[2].vector_from(corners[0]));
    let magnitude = normal.norm();
    let x = d.map(|corner| corner.x);
    let y = d.map(|corner| corner.y);
    let z = d.map(|corner| corner.z);
    let total = |f: [f64; 3]| f[0] + f[1] + f[2];
    let quadratic = |f: [f64; 3]| {
        let own = f[0] * f[0] + f[1] * f[1] + f[2] * f[2];
        (own + total(f) * total(f)) / 24.0
    };
    let cubic = |f: [f64; 3], g: [f64; 3], h: [f64; 3]| {
        let (sf, sg, sh) = (total(f), total(g), total(h));
        let mut mixed = 0.0;
        let mut own = 0.0;
        for k in 0..3 {
            mixed += f[k] * g[k] * sh + f[k] * h[k] * sg + g[k] * h[k] * sf;
            own += f[k] * g[k] * h[k];
        }
        (sf * sg * sh + mixed + 2.0 * own) / 120.0
    };
    let sum = [total(x), total(y), total(z)];
    let value = [
        (sum[0] * normal.x + sum[1] * normal.y + sum[2] * normal.z) / 18.0,
        normal.x * quadratic(x) / 2.0,
        normal.y * quadratic(y) / 2.0,
        normal.z * quadratic(z) / 2.0,
        normal.x / 2.0,
        normal.y / 2.0,
        normal.z / 2.0,
        normal.x * cubic(x, x, x) / 3.0,
        normal.y * cubic(y, y, y) / 3.0,
        normal.z * cubic(z, z, z) / 3.0,
        normal.x * cubic(x, x, y) / 2.0,
        normal.y * cubic(y, y, z) / 2.0,
        normal.z * cubic(z, z, x) / 2.0,
        magnitude * sum[0] / 6.0,
        magnitude * sum[1] / 6.0,
        magnitude * sum[2] / 6.0,
    ];
    let reach = d.iter().map(Vector3::norm).fold(0.0, f64::max);
    let bound = std::array::from_fn(|k| magnitude * reach.powi(DISTANCE_POWERS[k]));
    (value, bound)
}

pub(crate) struct FluxFrame<'a, 'ir> {
    pub(crate) chart: &'a Chart<'ir>,
    pub(crate) origin: Point3,
    pub(crate) scale: f64,
    pub(crate) reach: f64,
    /// The components whose accuracy the quadrature targets; the others
    /// ride along on the same panels.
    pub(crate) active: [bool; FLUX],
    pub(crate) exact_orientation: bool,
    pub(crate) span_bases: Option<&'a crate::canonical::surface::FaceSpanBases>,
}

pub(crate) struct Bridge {
    ends: Option<[([f64; 2], [f64; 2]); 2]>,
}

impl Bridge {
    pub(crate) fn of(
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        pieces: &[Piece<'_>],
        position: usize,
    ) -> Measure<Self> {
        let piece = &pieces[position];
        if !piece.synthesized() || pieces.len() < 2 {
            return Ok(Self { ends: None });
        }
        let before = &pieces[(position + pieces.len() - 1) % pieces.len()];
        let after = &pieces[(position + 1) % pieces.len()];
        let steps = [
            before.inversion_step(eval, chart, before.t1)?,
            after.inversion_step(eval, chart, after.t0)?,
        ];
        if steps.iter().flatten().all(|step| *step == 0.0) {
            return Ok(Self { ends: None });
        }
        let ends = [
            (piece.sample(eval, chart, piece.t0)?.uv, steps[0]),
            (piece.sample(eval, chart, piece.t1)?.uv, steps[1]),
        ];
        Ok(Self { ends: Some(ends) })
    }

    pub(crate) fn swept(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        t: f64,
        uv: [f64; 2],
        swept: f64,
    ) -> Measure<f64> {
        let Some([(from, start), (to, end)]) = self.ends else {
            return Ok(swept);
        };
        let partials = chart.partials(eval, uv[0], uv[1])?;
        let across =
            |step: [f64; 2]| step[0] * (to[1] - from[1]).abs() + step[1] * (to[0] - from[0]).abs();
        Ok(swept
            + partials.du.cross(partials.dv).norm() * ((1.0 - t) * across(start) + t * across(end)))
    }

    pub(crate) fn ends<const C: usize>(
        &self,
        axis: usize,
        inner: impl Fn([f64; 2]) -> Measure<[f64; C]>,
    ) -> Measure<[f64; C]> {
        let Some(ends) = self.ends else {
            return Ok([0.0; C]);
        };
        let mut moved = [0.0; C];
        for (uv, step) in ends {
            if step[axis] != 0.0 {
                let values = inner(uv)?;
                for k in 0..C {
                    moved[k] += values[k].abs() * step[axis];
                }
            }
        }
        Ok(moved)
    }
}

/// The quantity by which the breaks at a piece's crease crossings may stand off
/// the exact crossings. Across a knot line where a NURBS surface is only C0
/// the integrand jumps, and the break found there is off the line by its
/// own distance to it plus the remaining inversion step: over the piece
/// parameter that covers, the quadrature integrates the wrong side's
/// values, so the jump times that parameter span.
pub(crate) fn crease_shift<const C: usize>(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    piece: &Piece<'_>,
    density: impl Fn(f64) -> Measure<[f64; C]>,
) -> Measure<[f64; C]> {
    let Chart::Nurbs(nurbs) = chart else {
        return Ok([0.0; C]);
    };
    let (low, high) = (piece.t0.min(piece.t1), piece.t0.max(piece.t1));
    let mut shift = [0.0; C];
    for axis in 0..2 {
        let creases = nurbs.creases(axis);
        if creases.is_empty() {
            continue;
        }
        let knots = if axis == 0 {
            nurbs.u_breaks()
        } else {
            nurbs.v_breaks()
        };
        let period = nurbs.periods[axis];
        let distance = |values: &[f64], x: f64| {
            let values = if period.is_none() {
                let mid = values.partition_point(|&v| v < x);
                &values[mid.max(1) - 1..(mid + 1).min(values.len())]
            } else {
                values
            };
            values
                .iter()
                .map(|value| {
                    let offset = x - value;
                    nearest_lift(offset, 0.0, period).abs()
                })
                .fold(f64::INFINITY, f64::min)
        };
        for t in piece.knot_crossings(eval, chart, axis)? {
            let sample = piece.sample(eval, chart, t)?;
            let off = distance(&creases, sample.uv[axis]);
            if off > distance(knots, sample.uv[axis]) {
                continue;
            }
            let offset = off + sample.uncertainty[axis];
            if !offset.is_finite() {
                return Ok([f64::INFINITY; C]);
            }
            if offset == 0.0 {
                continue;
            }
            let span = (offset / sample.duv[axis].abs()).min(high - low);
            let right = density((t + span).min(high))?;
            let left = density((t - span).max(low))?;
            for k in 0..C {
                shift[k] += (right[k] - left[k]).abs() * span;
            }
        }
    }
    Ok(shift)
}

pub(crate) fn settled(swept: f64) -> Measure<f64> {
    if swept.is_finite() {
        Ok(swept)
    } else {
        Err(MeasureFailure::unavailable(
            UnavailableReason::EvaluationNoValue,
            None,
            "a boundary point's remaining inversion step is not determined",
        ))
    }
}

pub(crate) fn outer_breaks(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    piece: &Piece<'_>,
) -> Measure<Vec<f64>> {
    let mut breaks = piece.breaks();
    breaks.extend(piece.knot_crossings(eval, chart, 0)?);
    breaks.extend(piece.knot_crossings(eval, chart, 1)?);
    Ok(breaks)
}

fn not_converged() -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::QuadratureNotConverged,
        None,
        "the flux quadrature did not converge",
    )
}

const ORIENTATION_FLUX: usize = 4;

const ORIENTATION_TRACKED: usize = 2 * ORIENTATION_FLUX;

/// `1 / sqrt(3)` for the 2-point Gauss-Legendre rule (exact up to degree 3).
const GL2_NODE: f64 = 0.577_350_269_189_625_7;

/// `sqrt(3 / 5)` for the 3-point Gauss-Legendre rule (exact up to degree 5).
const GL3_NODE: f64 = 0.774_596_669_241_483_4;

fn orientation_density(partials: &Partials, origin: Point3) -> [f64; ORIENTATION_FLUX] {
    let normal = partials.du.cross(partials.dv);
    let d = partials.point.vector_from(origin);
    [d.dot(normal) / 3.0, normal.x, normal.y, normal.z]
}

fn orientation_scales(scale: f64, reach: f64) -> [f64; ORIENTATION_TRACKED] {
    let distance = reach.max(scale);
    let area = scale * scale;
    let vol = area * distance;
    [vol, area, area, area, vol, area, area, area]
}

fn orientation_inner_scales(scale: f64, reach: f64, width: f64) -> [f64; ORIENTATION_FLUX] {
    let distance = reach.max(scale);
    let area = scale * scale / width;
    [area * distance, area, area, area]
}

fn orientation_from_tracked(
    value: [f64; ORIENTATION_TRACKED],
    error: [f64; ORIENTATION_TRACKED],
) -> Flux {
    let mut flux = Flux::ZERO;
    flux.value[VOLUME] = value[0];
    flux.error[VOLUME] = error[0] + value[ORIENTATION_FLUX].abs();
    for axis in 0..3 {
        flux.value[CLOSURE + axis] = value[1 + axis];
        flux.error[CLOSURE + axis] = error[1 + axis] + value[ORIENTATION_FLUX + 1 + axis].abs();
    }
    flux
}

fn outer_sample<const C: usize, const T: usize>(
    sample: Sample,
    swept: f64,
    along_u: Option<f64>,
    (base, cut): (f64, Option<LoopCut<'_>>),
    across: impl FnOnce(f64, [f64; 2]) -> Measure<([f64; C], [f64; C])>,
    inner: impl FnOnce(f64, [f64; 2]) -> Measure<([f64; C], [f64; C])>,
) -> Measure<[f64; T]> {
    let mut out = [0.0; T];
    out[T - 1] = swept;
    let ((value, error), speed, sign) = if let Some(u0) = along_u {
        if sample.duv[1] == 0.0 {
            return Ok(out);
        }
        (
            across(sample.uv[1], [u0, sample.uv[0]])?,
            sample.duv[1],
            1.0,
        )
    } else {
        if sample.duv[0] == 0.0 {
            return Ok(out);
        }
        let v = cut.map_or(sample.uv[1], |cut| cut.wrap(base, sample.uv[1]));
        (inner(sample.uv[0], [base, v])?, sample.duv[0], -1.0)
    };
    for k in 0..C {
        out[k] = sign * value[k] * speed;
        out[C + k] = error[k] * speed.abs();
    }
    Ok(out)
}

/// Exact polynomial inner integral along `v` for `Plane`, `Cylinder`, and
/// single-nappe `Cone` charts using Gauss-Legendre quadrature (exact to
/// rounding for the polynomial degree in `v`).
fn linear_v_inner<const N: usize>(
    eval: &Eval<'_, '_>,
    procedural: &crate::canonical::surface::procedural::ProceduralChart<'_>,
    coord: f64,
    [from, to]: [f64; 2],
    origin: Point3,
    integrand: &impl Fn(&Partials) -> [f64; N],
) -> Measure<Option<([f64; N], [f64; N])>> {
    let span = to - from;
    let mid = from.midpoint(to);
    if !from.is_finite() || !to.is_finite() || !span.is_finite() || !mid.is_finite() {
        return Ok(None);
    }
    if span == 0.0 {
        return Ok(Some(([0.0; N], [0.0; N])));
    }
    let partials = procedural.partials(eval, coord, mid)?;
    let values = integrand(&partials);
    let mut sum = [0.0; N];
    let mut error = [0.0; N];
    let normal = partials.du.cross(partials.dv);
    let n_norm = normal.norm();
    let base_scale = span.abs() * n_norm;
    let disp = partials.point.vector_from(origin).norm() + 0.5 * span.abs() * partials.dv.norm();
    for k in 0..N {
        let term = span * values[k];
        if !term.is_finite() {
            return Ok(None);
        }
        sum[k] = term;
        let bound = if k == 0 {
            base_scale * disp
        } else {
            base_scale
        };
        let err = 32.0 * f64::EPSILON * bound.max(term.abs());
        if !err.is_finite() {
            return Ok(None);
        }
        error[k] = err;
    }
    Ok(Some((sum, error)))
}

fn analytic_inner_polynomial<const K: usize>(
    chart: &Chart<'_>,
    u: f64,
    [from, to]: [f64; 2],
    orientation_only: bool,
    mut eval_density: impl FnMut(&Partials) -> [f64; K],
) -> Option<([f64; K], [f64; K])> {
    let points: &[(f64, f64)] = match chart {
        Chart::Plane(_) | Chart::Cylinder(_) => {
            if orientation_only {
                &[(0.0, 2.0)]
            } else {
                &[(-GL2_NODE, 1.0), (GL2_NODE, 1.0)]
            }
        }
        Chart::Cone(cone) => {
            let r0 = cone.rho0 + cone.tau * from;
            let r1 = cone.rho0 + cone.tau * to;
            if !r0.is_finite() || !r1.is_finite() || r0 * r1 < 0.0 {
                return None;
            }
            if orientation_only {
                &[(-GL2_NODE, 1.0), (GL2_NODE, 1.0)]
            } else {
                &[
                    (-GL3_NODE, 5.0 / 9.0),
                    (0.0, 8.0 / 9.0),
                    (GL3_NODE, 5.0 / 9.0),
                ]
            }
        }
        _ => return None,
    };
    let half = 0.5 * (to - from);
    let mid = 0.5 * (from + to);
    if !half.is_finite() || !mid.is_finite() {
        return None;
    }
    if half == 0.0 {
        return Some(([0.0; K], [0.0; K]));
    }
    let mut sum = [0.0; K];
    let mut mag = [0.0; K];
    for &(node, weight) in points {
        let s = mid + half * node;
        let partials = chart.closed_partials(u, s)?;
        let values = eval_density(&partials);
        let factor = half * weight;
        for k in 0..K {
            let term = factor * values[k];
            if !term.is_finite() {
                return None;
            }
            sum[k] += term;
            mag[k] += term.abs();
        }
    }
    let mut err = [0.0; K];
    for k in 0..K {
        if !sum[k].is_finite() || !mag[k].is_finite() {
            return None;
        }
        err[k] = 16.0 * f64::EPSILON * mag[k];
    }
    Some((sum, err))
}

fn gauss_rule(degree: usize, solid: bool) -> Option<&'static [(f64, f64)]> {
    Some(match (degree, solid) {
        (2, false) | (1, true) => &[
            (-GL3_NODE, 5.0 / 9.0),
            (0.0, 8.0 / 9.0),
            (GL3_NODE, 5.0 / 9.0),
        ],
        (3, false) | (2, true) => &[
            (-0.906_179_845_938_664, 0.236_926_885_056_189_08),
            (-0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
            (0.0, 128.0 / 225.0),
            (0.538_469_310_105_683_1, 0.478_628_670_499_366_47),
            (0.906_179_845_938_664, 0.236_926_885_056_189_08),
        ],
        (4, false) => &[
            (-0.932_469_514_203_152, 0.171_324_492_379_170_36),
            (-0.661_209_386_466_264_5, 0.360_761_573_048_138_6),
            (-0.238_619_186_083_196_9, 0.467_913_934_572_691_04),
            (0.238_619_186_083_196_9, 0.467_913_934_572_691_04),
            (0.661_209_386_466_264_5, 0.360_761_573_048_138_6),
            (0.932_469_514_203_152, 0.171_324_492_379_170_36),
        ],
        (5, false) | (3, true) => &[
            (-0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
            (-0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
            (-0.525_532_409_916_329, 0.313_706_645_877_887_27),
            (-0.183_434_642_495_649_8, 0.362_683_783_378_362),
            (0.183_434_642_495_649_8, 0.362_683_783_378_362),
            (0.525_532_409_916_329, 0.313_706_645_877_887_27),
            (0.796_666_477_413_626_7, 0.222_381_034_453_374_48),
            (0.960_289_856_497_536_3, 0.101_228_536_290_376_26),
        ],
        _ => return None,
    })
}

fn polynomial_inner<const K: usize>(
    column: &Column<'_, '_>,
    eval: &Eval<'_, '_>,
    interval: [f64; 2],
    density: impl Fn(&Partials) -> [f64; K],
) -> Measure<Option<([f64; K], [f64; K])>> {
    let Some((degree, knots)) = column.polynomial(interval) else {
        return Ok(None);
    };
    let Some(rule) = gauss_rule(degree, K == FLUX) else {
        return Ok(None);
    };
    let [from, to] = interval;
    let (low, high, sign) = if from <= to {
        (from, to, 1.0)
    } else {
        (to, from, -1.0)
    };
    let mut sum = [0.0; K];
    let mut error = [0.0; K];
    eval.charge(knots.len())?;
    let mut xs = [0.0; 8];
    let mut partials_buf = [Partials {
        point: Point3::new(0.0, 0.0, 0.0),
        du: Vector3::new(0.0, 0.0, 0.0),
        dv: Vector3::new(0.0, 0.0, 0.0),
    }; 8];
    for span in knots.windows(2) {
        let (a, b) = (span[0].max(low), span[1].min(high));
        if a >= b {
            continue;
        }
        let half = 0.5 * (b - a);
        let mid = a.midpoint(b);
        eval.charge(rule.len())?;
        if rule.len() <= 8 {
            for (slot, &(node, _)) in xs[..rule.len()].iter_mut().zip(rule) {
                let at = mid + half * node;
                if !(a < at && at < b) {
                    return Ok(None);
                }
                *slot = at;
            }
            if column.sample_span_partials_into(eval, &xs[..rule.len()], &mut partials_buf)? {
                for (partials, &(_, weight)) in partials_buf[..rule.len()].iter().zip(rule) {
                    let values = density(partials);
                    for k in 0..K {
                        let term = sign * half * weight * values[k];
                        sum[k] += term;
                        error[k] += f64::EPSILON * (32.0 * term.abs() + sum[k].abs());
                    }
                }
                continue;
            }
        }
        for &(node, weight) in rule {
            let at = mid + half * node;
            if !(a < at && at < b) {
                return Ok(None);
            }
            let values = density(&column.partials(eval, at)?);
            for k in 0..K {
                let term = sign * half * weight * values[k];
                sum[k] += term;
                error[k] += f64::EPSILON * (32.0 * term.abs() + sum[k].abs());
            }
        }
    }
    Ok(sum
        .iter()
        .chain(&error)
        .all(|v| v.is_finite())
        .then_some((sum, error)))
}

/// Integrate r (R + r cos v) times the radial and axial normals.
/// Transform the endpoints as well as u to include the reversed Jacobian.
fn revolution_orientation(
    chart: &Chart<'_>,
    u: f64,
    [from, to]: [f64; 2],
    origin: Point3,
) -> Option<([f64; 4], [f64; 4])> {
    let (center, e1, e2, axis, major, r, u, from, to) = match chart {
        Chart::Sphere(s) => (s.center, s.e1, s.e2, s.axis, 0.0, s.radius, u, from, to),
        Chart::Torus(t) => {
            let (angle, start) = t.standard(u, from);
            (
                t.center,
                t.e1,
                t.e2,
                t.axis,
                t.major,
                t.minor,
                angle,
                start,
                t.standard(u, to).1,
            )
        }
        _ => return None,
    };
    let (su, cu) = u.portable_sin_cos();
    let radial = e1.scale(cu) + e2.scale(su);
    let tangent = e2.scale(cu) - e1.scale(su);
    let a = tangent.cross(axis);
    let b = radial.cross(tangent);
    let half = 0.5 * (to - from);
    let (sh, ch) = half.portable_sin_cos();
    let (sm, cm) = from.midpoint(to).portable_sin_cos();
    let cos = 2.0 * sh * cm;
    let sin = 2.0 * sh * sm;
    let cos2 = half + (cm * cm - sm * sm) * sh * ch;
    let sin_cos = 2.0 * sm * cm * sh * ch;
    let radial_integral = r * (major * cos + r * cos2);
    let axial_integral = r * (major * sin + r * sin_cos);
    let normal = a.scale(radial_integral) + b.scale(axial_integral);
    let displacement = center.vector_from(origin);
    let volume = (displacement.dot(normal)
        + radial.dot(a) * (major * radial_integral + r * r * (major * (to - from) + r * cos)))
        / 3.0;
    let value = [volume, normal.x, normal.y, normal.z];
    let scale = r.abs() * (major.abs() + r.abs()) * (to - from).abs();
    let mut error = [32.0 * f64::EPSILON * scale; 4];
    error[0] *= displacement.norm() + major.abs() + r.abs();
    value
        .iter()
        .chain(&error)
        .all(|v| v.is_finite())
        .then_some((value, error))
}

fn eval_gk15_flux_panel<const K: usize>(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    a: f64,
    b: f64,
    eval_density: impl Fn(&Partials) -> [f64; K],
) -> Measure<[[f64; K]; NODES]> {
    let xs = gauss_kronrod_nodes(a, b);
    let mut partials_buf = [Partials {
        point: Point3::new(0.0, 0.0, 0.0),
        du: Vector3::new(0.0, 0.0, 0.0),
        dv: Vector3::new(0.0, 0.0, 0.0),
    }; NODES];
    if column.sample_span_partials_into(eval, &xs, &mut partials_buf)? {
        return Ok(std::array::from_fn(|node| {
            eval_density(&partials_buf[node])
        }));
    }
    sample_in_order(&xs, NODE_ORDER, |x| {
        Ok(eval_density(&column.partials(eval, x)?))
    })
}

fn eval_gk15_orientation_panel(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    a: f64,
    b: f64,
    origin: Point3,
) -> Measure<[[f64; ORIENTATION_FLUX]; NODES]> {
    let xs = gauss_kronrod_nodes(a, b);
    if let Some(fluxes) = column.sample_span_orientation_flux::<NODES>(eval, &xs, origin)? {
        return Ok(fluxes);
    }
    sample_in_order(&xs, NODE_ORDER, |x| {
        Ok(orientation_density(&column.partials(eval, x)?, origin))
    })
}

fn accumulate_orientation_batch<const K: usize>(
    vals: &[[f64; ORIENTATION_FLUX]; K],
    rule: &[(f64, f64)],
    sign: f64,
    half: f64,
    sum: &mut [f64; ORIENTATION_FLUX],
    error: &mut [f64; ORIENTATION_FLUX],
) {
    for (values, &(_, weight)) in vals.iter().zip(rule) {
        for k in 0..ORIENTATION_FLUX {
            let term = sign * half * weight * values[k];
            sum[k] += term;
            error[k] += f64::EPSILON * (32.0 * term.abs() + sum[k].abs());
        }
    }
}

fn polynomial_orientation_inner(
    column: &Column<'_, '_>,
    eval: &Eval<'_, '_>,
    interval: [f64; 2],
    origin: Point3,
) -> Measure<Option<([f64; ORIENTATION_FLUX], [f64; ORIENTATION_FLUX])>> {
    let Some((degree, knots)) = column.polynomial(interval) else {
        return Ok(None);
    };
    let Some(rule) = gauss_rule(degree, false) else {
        return Ok(None);
    };
    let [from, to] = interval;
    let (low, high, sign) = if from <= to {
        (from, to, 1.0)
    } else {
        (to, from, -1.0)
    };
    let mut sum = [0.0; ORIENTATION_FLUX];
    let mut error = [0.0; ORIENTATION_FLUX];
    eval.charge(knots.len())?;
    let mut xs = [0.0; 8];
    for span in knots.windows(2) {
        let (a, b) = (span[0].max(low), span[1].min(high));
        if a >= b {
            continue;
        }
        let half = 0.5 * (b - a);
        let mid = a.midpoint(b);
        eval.charge(rule.len())?;
        for (slot, &(node, _)) in xs[..rule.len()].iter_mut().zip(rule) {
            let at = mid + half * node;
            if !(a < at && at < b) {
                return Ok(None);
            }
            *slot = at;
        }
        let fused = match rule.len() {
            3 => {
                let batch = [xs[0], xs[1], xs[2]];
                column
                    .sample_span_orientation_flux::<3>(eval, &batch, origin)?
                    .map(|vals| {
                        accumulate_orientation_batch(&vals, rule, sign, half, &mut sum, &mut error);
                    })
                    .is_some()
            }
            5 => {
                let batch = [xs[0], xs[1], xs[2], xs[3], xs[4]];
                column
                    .sample_span_orientation_flux::<5>(eval, &batch, origin)?
                    .map(|vals| {
                        accumulate_orientation_batch(&vals, rule, sign, half, &mut sum, &mut error);
                    })
                    .is_some()
            }
            6 => {
                let batch = [xs[0], xs[1], xs[2], xs[3], xs[4], xs[5]];
                column
                    .sample_span_orientation_flux::<6>(eval, &batch, origin)?
                    .map(|vals| {
                        accumulate_orientation_batch(&vals, rule, sign, half, &mut sum, &mut error);
                    })
                    .is_some()
            }
            8 => {
                let batch = [xs[0], xs[1], xs[2], xs[3], xs[4], xs[5], xs[6], xs[7]];
                column
                    .sample_span_orientation_flux::<8>(eval, &batch, origin)?
                    .map(|vals| {
                        accumulate_orientation_batch(&vals, rule, sign, half, &mut sum, &mut error);
                    })
                    .is_some()
            }
            _ => false,
        };
        if fused {
            continue;
        }
        for &(node, weight) in rule {
            let at = mid + half * node;
            if !(a < at && at < b) {
                return Ok(None);
            }
            let values = orientation_density(&column.partials(eval, at)?, origin);
            for k in 0..ORIENTATION_FLUX {
                let term = sign * half * weight * values[k];
                sum[k] += term;
                error[k] += f64::EPSILON * (32.0 * term.abs() + sum[k].abs());
            }
        }
    }
    Ok(sum
        .iter()
        .chain(&error)
        .all(|v| v.is_finite())
        .then_some((sum, error)))
}

fn gk7_first_inner_orientation(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    interval: [f64; 2],
    breaks: &[f64],
    target: Target<ORIENTATION_FLUX>,
    origin: Point3,
) -> Measure<([f64; ORIENTATION_FLUX], [f64; ORIENTATION_FLUX])> {
    let [start, end] = interval;
    let (low, high, sign) = if end < start {
        (end, start, -1.0)
    } else {
        (start, end, 1.0)
    };
    if low == high {
        return Ok(([0.0; ORIENTATION_FLUX], [0.0; ORIENTATION_FLUX]));
    }
    let try_span = |a: f64,
                    b: f64,
                    span_frac: f64|
     -> Measure<([f64; ORIENTATION_FLUX], [f64; ORIENTATION_FLUX])> {
        let xs7 = nodes_gk7(a, b);
        if let Some(vals7) = column.sample_span_orientation_flux::<NODES_GK7>(eval, &xs7, origin)? {
            eval.charge(NODES_GK7)?;
            let (v7, e7) = GK7.value_error(a, b, &vals7);
            let accepted = (0..ORIENTATION_FLUX).all(|k| {
                let goal = target.relative * v7[k].abs().max(target.scale[k] * span_frac);
                v7[k].is_finite() && e7[k].is_finite() && e7[k] <= goal
            });
            if accepted {
                return Ok((v7, e7));
            }
        }
        let mut charge = |units| eval.charge(units);
        let mut eval_panel =
            |pa: f64, pb: f64| eval_gk15_orientation_panel(eval, column, pa, pb, origin);
        let integral = integrate_panels(
            &mut charge,
            &mut eval_panel,
            a,
            b,
            &[],
            &GK15,
            RuleSpec::gk15(target),
        )?;
        if !integral.converged {
            return Err(not_converged());
        }
        Ok((integral.value, integral.error))
    };
    if !breaks.iter().any(|&t| t > low && t < high) {
        let (mut value, error) = try_span(low, high, 1.0)?;
        if sign < 0.0 {
            for v in &mut value {
                *v = -*v;
            }
        }
        return Ok((value, error));
    }
    let mut cuts: Vec<f64> = std::iter::once(low)
        .chain(breaks.iter().copied().filter(|t| *t > low && *t < high))
        .chain(std::iter::once(high))
        .collect();
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let total_width = high - low;
    let span_cap = if cuts.len() > 1 { cuts.len() - 1 } else { 0 };
    let mut span_vals = Vec::with_capacity(span_cap);
    let mut span_errs = Vec::with_capacity(span_cap);
    for pair in cuts.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let span_frac = if total_width > 0.0 {
            (b - a) / total_width
        } else {
            0.0
        };
        let (v, e) = try_span(a, b, span_frac)?;
        span_vals.push(v);
        span_errs.push(e);
    }
    let value = std::array::from_fn(|k| sign * compensated(span_vals.iter().map(|v| v[k])));
    let error = std::array::from_fn(|k| span_errs.iter().map(|e| e[k]).sum());
    Ok((value, error))
}

impl FluxFrame<'_, '_> {
    fn is_orientation_only(&self) -> bool {
        self.active == ORIENTATION_COMPONENTS
    }

    fn tracked(&self) -> [bool; TRACKED] {
        std::array::from_fn(|k| self.active[k % FLUX])
    }

    fn isoline_orientation(
        &self,
        eval: &Eval<'_, '_>,
        column: &Column<'_, '_>,
        [from, to]: [f64; 2],
        (breaks, width): (&[f64], f64),
    ) -> Measure<([f64; ORIENTATION_FLUX], [f64; ORIENTATION_FLUX])> {
        if let Some((value, error)) = column
            .affine(eval)?
            .and_then(|a| a.orientation(from, to, self.origin))
        {
            return Ok((value, error));
        }
        if self.exact_orientation {
            if let Some(exact) =
                polynomial_orientation_inner(column, eval, [from, to], self.origin)?
            {
                return Ok(exact);
            }
        }
        let target = Target::inner(orientation_inner_scales(self.scale, self.reach, width));
        if self.exact_orientation && column.is_rational_nurbs() {
            return gk7_first_inner_orientation(
                eval,
                column,
                [from, to],
                breaks,
                target,
                self.origin,
            );
        }
        let mut charge = |units| eval.charge(units);
        let mut eval_panel =
            |a: f64, b: f64| eval_gk15_orientation_panel(eval, column, a, b, self.origin);
        let integral = integrate_panels(
            &mut charge,
            &mut eval_panel,
            from,
            to,
            breaks,
            &GK15,
            RuleSpec::gk15(target),
        )?;
        if !integral.converged {
            return Err(not_converged());
        }
        Ok((integral.value, integral.error))
    }

    fn inner_components<const N: usize>(
        &self,
        eval: &Eval<'_, '_>,
        (along_u, coord, interval): (bool, f64, [f64; 2]),
        span_bases: Option<&[Option<SpanBasis>]>,
        orientation_only: bool,
        (integrand, extra_exact): (
            impl Fn(&Partials) -> [f64; N],
            impl FnOnce() -> Option<([f64; N], [f64; N])>,
        ),
        isoline: impl FnOnce(&Column<'_, '_>, (&[f64], f64)) -> Measure<([f64; N], [f64; N])>,
    ) -> Measure<([f64; N], [f64; N])> {
        if !along_u {
            if orientation_only {
                if let Chart::Procedural(procedural) = self.chart {
                    if procedural.linear_v {
                        if let Some(exact) = linear_v_inner(
                            eval,
                            procedural,
                            coord,
                            interval,
                            self.origin,
                            &integrand,
                        )? {
                            return Ok(exact);
                        }
                    }
                }
            }
            if let Some(exact) =
                analytic_inner_polynomial(self.chart, coord, interval, orientation_only, &integrand)
            {
                eval.charge(1)?;
                return Ok(exact);
            }
            if let Some(exact) = extra_exact() {
                eval.charge(1)?;
                return Ok(exact);
            }
        }
        let column =
            Column::with_axis(eval, self.chart, along_u, coord, span_bases, Some(interval))?;
        isoline(&column, self.chart.isoline_breaks(usize::from(along_u)))
    }

    fn inner_orientation(
        &self,
        eval: &Eval<'_, '_>,
        along_u: bool,
        coord: f64,
        interval: [f64; 2],
        span_bases: Option<&[Option<SpanBasis>]>,
    ) -> Measure<([f64; ORIENTATION_FLUX], [f64; ORIENTATION_FLUX])> {
        self.inner_components(
            eval,
            (along_u, coord, interval),
            span_bases,
            true,
            (
                |partials| orientation_density(partials, self.origin),
                || {
                    self.exact_orientation
                        .then(|| revolution_orientation(self.chart, coord, interval, self.origin))
                        .flatten()
                },
            ),
            |column, breaks| self.isoline_orientation(eval, column, interval, breaks),
        )
    }

    fn isoline_flux(
        &self,
        eval: &Eval<'_, '_>,
        column: &Column<'_, '_>,
        [from, to]: [f64; 2],
        (breaks, width): (&[f64], f64),
    ) -> Measure<([f64; FLUX], [f64; FLUX])> {
        if self.active == SOLID_COMPONENTS {
            if let Some(exact) = polynomial_inner(column, eval, [from, to], |p| {
                let mut values = density(p, self.origin);
                values[AREA_MOMENTS..].fill(0.0);
                values
            })? {
                return Ok(exact);
            }
        }
        let mut charge = |units| eval.charge(units);
        let mut eval_panel =
            |a: f64, b: f64| eval_gk15_flux_panel(eval, column, a, b, |p| density(p, self.origin));
        let scale = scales(self.scale, self.reach);
        let integral = integrate_panels(
            &mut charge,
            &mut eval_panel,
            from,
            to,
            breaks,
            &GK15,
            RuleSpec::gk15(
                Target::inner(std::array::from_fn(|k| scale[k] / width)).with_active(self.active),
            ),
        )?;
        if !integral.converged {
            return Err(not_converged());
        }
        Ok((integral.value, integral.error))
    }

    fn inner(
        &self,
        eval: &Eval<'_, '_>,
        along_u: bool,
        coord: f64,
        interval: [f64; 2],
        span_bases: Option<&[Option<SpanBasis>]>,
    ) -> Measure<([f64; FLUX], [f64; FLUX])> {
        self.inner_components(
            eval,
            (along_u, coord, interval),
            span_bases,
            false,
            (|partials| density(partials, self.origin), || None),
            |column, breaks| self.isoline_flux(eval, column, interval, breaks),
        )
    }

    fn along_u(&self) -> Option<f64> {
        match self.chart {
            Chart::Nurbs(nurbs) if self.chart.inner_along_u() => Some(nurbs.domain[0][0]),
            _ => None,
        }
    }

    pub(crate) fn loop_flux(
        &self,
        eval: &Eval<'_, '_>,
        resolved: &ResolvedLoop<'_>,
        base: f64,
        cut: Option<LoopCut<'_>>,
    ) -> Measure<Flux> {
        let distance = self.reach.max(self.scale);
        if self.is_orientation_only() {
            return self.loop_flux_tracked::<ORIENTATION_FLUX, { ORIENTATION_TRACKED + 1 }>(
                eval,
                resolved,
                (base, cut),
                {
                    let base = orientation_scales(self.scale, self.reach);
                    let scales = std::array::from_fn(|k| {
                        if k < ORIENTATION_TRACKED {
                            base[k]
                        } else {
                            self.scale * self.scale
                        }
                    });
                    let mut active = [true; ORIENTATION_TRACKED + 1];
                    active[ORIENTATION_TRACKED] = false;
                    Target::outer(scales).with_active(active)
                },
                (
                    |eval, v, u, bases| self.inner_orientation(eval, true, v, u, bases),
                    |eval, u, v, bases| self.inner_orientation(eval, false, u, v, bases),
                ),
                |value, error, boundary_err, swept| {
                    let mut flux = orientation_from_tracked(
                        std::array::from_fn(|k| value[k]),
                        std::array::from_fn(|k| error[k]),
                    );
                    flux.error[VOLUME] += boundary_err[0] + swept * distance / 3.0;
                    for axis in 0..3 {
                        flux.error[CLOSURE + axis] += boundary_err[1 + axis] + swept;
                    }
                    flux
                },
            );
        }
        let base_scales = scales(self.scale, self.reach);
        let full_scales = std::array::from_fn(|k| {
            if k < TRACKED {
                base_scales[k]
            } else {
                self.scale * self.scale
            }
        });
        let tracked = self.tracked();
        let active = std::array::from_fn(|k| if k < TRACKED { tracked[k] } else { false });
        let swept_factor = [
            distance / 3.0,
            distance * distance / 2.0,
            distance * distance / 2.0,
            distance * distance / 2.0,
            1.0,
            1.0,
            1.0,
            distance.powi(3) / 2.0,
            distance.powi(3) / 2.0,
            distance.powi(3) / 2.0,
            distance.powi(3) / 2.0,
            distance.powi(3) / 2.0,
            distance.powi(3) / 2.0,
            distance,
            distance,
            distance,
        ];
        self.loop_flux_tracked::<FLUX, { TRACKED + 1 }>(
            eval,
            resolved,
            (base, cut),
            Target::outer(full_scales).with_active(active),
            (
                |eval, v, u, bases| self.inner(eval, true, v, u, bases),
                |eval, u, v, bases| self.inner(eval, false, u, v, bases),
            ),
            |value, error, boundary_err, swept| Flux {
                value: std::array::from_fn(|k| value[k]),
                error: std::array::from_fn(|k| {
                    error[k] + value[k + FLUX].abs() + boundary_err[k] + swept * swept_factor[k]
                }),
            },
        )
    }

    fn loop_flux_tracked<const C: usize, const T: usize>(
        &self,
        eval: &Eval<'_, '_>,
        resolved: &ResolvedLoop<'_>,
        (base, cut): (f64, Option<LoopCut<'_>>),
        target: Target<T>,
        (inner_across, inner): (
            impl Fn(
                    &Eval<'_, '_>,
                    f64,
                    [f64; 2],
                    Option<&[Option<SpanBasis>]>,
                ) -> Measure<([f64; C], [f64; C])>
                + Sync,
            impl Fn(
                    &Eval<'_, '_>,
                    f64,
                    [f64; 2],
                    Option<&[Option<SpanBasis>]>,
                ) -> Measure<([f64; C], [f64; C])>
                + Sync,
        ),
        flux_of: impl Fn([f64; T], [f64; T], [f64; C], f64) -> Flux,
    ) -> Measure<Flux> {
        let along_u = self.along_u();
        let owned_bases;
        let bases = match self.span_bases {
            Some(fb) => fb.get(self.chart, along_u.is_some()),
            None => {
                owned_bases = self.chart.span_bases(along_u.is_some());
                owned_bases.as_deref()
            }
        };
        let mut flux = Flux::ZERO;
        let mut swept_total = 0.0_f64;
        let mut boundary_err = [0.0_f64; C];
        for (position, piece) in resolved.pieces.iter().enumerate() {
            let bridge = Bridge::of(eval, self.chart, &resolved.pieces, position)?;
            let node = |eval: &Eval<'_, '_>, t: f64, sample: Sample| -> Measure<[f64; T]> {
                let swept = bridge.swept(eval, self.chart, t, sample.uv, sample.swept)?;
                outer_sample(
                    sample,
                    swept,
                    along_u,
                    (base, cut),
                    |v, u| inner_across(eval, v, u, bases),
                    |u, v| inner(eval, u, v, bases),
                )
            };
            let integral = integrate_piece(
                eval,
                self.chart,
                piece,
                &LoopCut::breaks(
                    cut.as_ref(),
                    position,
                    outer_breaks(eval, self.chart, piece)?,
                ),
                target,
                &node,
            )?;
            if !integral.converged {
                return Err(not_converged());
            }
            let shift: [f64; C] = crease_shift(eval, self.chart, piece, |t| {
                node(eval, t, piece.sample(eval, self.chart, t)?)
                    .map(|vals| std::array::from_fn(|k| vals[k]))
            })?;
            let ends = match along_u {
                Some(u0) => bridge.ends(1, |[u, v]| {
                    inner_across(eval, v, [u0, u], bases).map(|(row, _)| row)
                })?,
                None => bridge.ends(0, |[u, v]| {
                    let v = cut.map_or(v, |cut| cut.wrap(base, v));
                    inner(eval, u, [base, v], bases).map(|(col, _)| col)
                })?,
            };
            for k in 0..C {
                boundary_err[k] += settled(shift[k] + ends[k])?;
            }
            swept_total += integral.value[T - 1].abs();
            flux = flux.add(flux_of(integral.value, integral.error, [0.0; C], 0.0), 1.0);
        }
        let swept = settled(swept_total)?;
        Ok(flux.add(flux_of([0.0; T], [0.0; T], boundary_err, swept), 1.0))
    }

    pub(crate) fn domain_flux(&self, eval: &Eval<'_, '_>, region: &Region) -> Measure<Flux> {
        let (u, v, u_breaks) = match self.chart {
            Chart::Nurbs(nurbs) => {
                let [u, v] = nurbs.domain;
                (u, v, nurbs.u_breaks())
            }
            chart => match chart.closed_span() {
                Some(span) => ([0.0, TAU], [region.base, region.base + span], &[][..]),
                None => {
                    return Err(MeasureFailure::unavailable(
                        UnavailableReason::RegionDomainUnsupported,
                        None,
                        "the carrier has no finite domain",
                    ))
                }
            },
        };
        self.strip_flux(eval, u, v, u_breaks)
    }

    fn strip_flux(
        &self,
        eval: &Eval<'_, '_>,
        [u0, u1]: [f64; 2],
        v: [f64; 2],
        u_breaks: &[f64],
    ) -> Measure<Flux> {
        let owned_bases;
        let bases = match self.span_bases {
            Some(fb) => fb.get(self.chart, false),
            None => {
                owned_bases = self.chart.span_bases(false);
                owned_bases.as_deref()
            }
        };
        if self.is_orientation_only() {
            let mut charge = |units| eval.charge(units);
            let mut integrand = |u: f64| -> Measure<[f64; ORIENTATION_TRACKED]> {
                let (value, error) = self.inner_orientation(eval, false, u, v, bases)?;
                Ok(std::array::from_fn(|k| {
                    if k < ORIENTATION_FLUX {
                        value[k]
                    } else {
                        error[k - ORIENTATION_FLUX]
                    }
                }))
            };
            let integral = integrate_point(
                &mut charge,
                &mut integrand,
                None,
                [u0, u1],
                u_breaks,
                &GK15,
                RuleSpec::gk15(Target::outer(orientation_scales(self.scale, self.reach))),
            )?;
            if !integral.converged {
                return Err(not_converged());
            }
            return Ok(orientation_from_tracked(integral.value, integral.error));
        }
        let mut charge = |units| eval.charge(units);
        let mut integrand = |u: f64| -> Measure<[f64; TRACKED]> {
            let (value, error) = self.inner(eval, false, u, v, bases)?;
            Ok(std::array::from_fn(|k| {
                if k < FLUX {
                    value[k]
                } else {
                    error[k - FLUX]
                }
            }))
        };
        let integral = integrate_point(
            &mut charge,
            &mut integrand,
            None,
            [u0, u1],
            u_breaks,
            &GK15,
            RuleSpec::gk15(
                Target::outer(scales(self.scale, self.reach)).with_active(self.tracked()),
            ),
        )?;
        if !integral.converged {
            return Err(not_converged());
        }
        Ok(Flux {
            value: std::array::from_fn(|k| integral.value[k]),
            error: std::array::from_fn(|k| integral.error[k] + integral.value[k + FLUX].abs()),
        })
    }

    pub(crate) fn region_flux(
        &self,
        eval: &Eval<'_, '_>,
        region: &Region,
        resolved: &[Option<&ResolvedLoop<'_>>],
    ) -> Measure<Flux> {
        let mut flux = Flux::ZERO;
        for part in region.parts(resolved) {
            match part {
                RegionPart::Loop {
                    factor,
                    resolved,
                    cut,
                    ..
                } => {
                    flux = flux.add(self.loop_flux(eval, resolved, region.base, cut)?, factor);
                }
                RegionPart::Domain { factor } => {
                    flux = flux.add(self.domain_flux(eval, region)?, factor);
                }
                RegionPart::Top(intervals) => {
                    let Some(span) = self.chart.closed_span() else {
                        continue;
                    };
                    for interval in intervals {
                        let strip = self.strip_flux(
                            eval,
                            *interval,
                            [region.base, region.base + span],
                            &[],
                        )?;
                        flux = flux.add(strip, 1.0);
                    }
                }
            }
        }
        Ok(flux)
    }
}

#[cfg(test)]
pub(crate) fn inner_flux_for_test(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    coord: f64,
    interval: [f64; 2],
    origin: Point3,
    scale: f64,
    orientation_only: bool,
) -> Measure<Vec<f64>> {
    let frame = FluxFrame {
        chart,
        origin,
        scale,
        reach: scale,
        active: if orientation_only {
            ORIENTATION_COMPONENTS
        } else {
            SOLID_COMPONENTS
        },
        exact_orientation: false,
        span_bases: None,
    };
    if orientation_only {
        Ok(frame
            .inner_orientation(eval, false, coord, interval, None)?
            .0
            .to_vec())
    } else {
        Ok(frame.inner(eval, false, coord, interval, None)?.0.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use super::{AREA_MOMENTS, CLOSURE, VOLUME};

    #[test]
    fn analytic_inner_polynomial_matches_adaptive_quadrature_on_plane_cylinder_and_cone() {
        use super::{analytic_inner_polynomial, density, orientation_density, FLUX};
        use crate::canonical::surface::{Chart, ConeChart, CylinderChart, PlaneChart};
        use crate::quadrature::{integrate_point, RuleSpec, Target, GK15};
        use cadmpeg_ir::math::{Point3, Vector3};

        let origin = Point3::new(1.25, -2.5, 0.75);
        let charts = [
            Chart::Plane(PlaneChart {
                origin: Point3::new(0.5, 1.0, -0.25),
                eu: Vector3::new(1.0, 0.0, 0.0),
                ev: Vector3::new(0.0, 1.0, 0.0),
                h: 2.0,
            }),
            Chart::Cylinder(CylinderChart {
                origin: Point3::new(-0.3, 0.4, 0.8),
                e1: Vector3::new(1.0, 0.0, 0.0),
                e2: Vector3::new(0.0, 1.0, 0.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                radius: 3.5,
                h: 1.5,
            }),
            Chart::Cone(ConeChart {
                origin: Point3::new(0.2, -0.6, 0.1),
                e1: Vector3::new(1.0, 0.0, 0.0),
                e2: Vector3::new(0.0, 1.0, 0.0),
                axis: Vector3::new(0.0, 0.0, 1.0),
                rho0: 2.0,
                tau: 0.4,
                ratio: 1.0,
                h: 1.2,
            }),
        ];

        for chart in &charts {
            let u = 0.7;
            let interval = [0.25, 2.75];
            let (full_exact, full_err) =
                analytic_inner_polynomial(chart, u, interval, false, |p| density(p, origin))
                    .expect("polynomial chart");
            let mut charge = |_units: usize| Ok(());
            let mut eval_full = |s: f64| {
                let p = chart.closed_partials(u, s).expect("closed partials");
                Ok(density(&p, origin))
            };
            let ref_full = integrate_point(
                &mut charge,
                &mut eval_full,
                None,
                interval,
                &[],
                &GK15,
                RuleSpec::gk15(Target::inner([1.0; FLUX])),
            )
            .expect("adaptive quadrature");
            for k in 0..FLUX {
                let tol = 1.0e-11 * (1.0 + ref_full.value[k].abs()) + full_err[k];
                assert!(
                    (full_exact[k] - ref_full.value[k]).abs() <= tol,
                    "component {k}: exact={} ref={}",
                    full_exact[k],
                    ref_full.value[k]
                );
            }

            let (orient_exact, orient_err) =
                analytic_inner_polynomial(chart, u, interval, true, |p| {
                    orientation_density(p, origin)
                })
                .expect("polynomial orientation chart");
            assert!((orient_exact[0] - full_exact[VOLUME]).abs() <= 1.0e-12 + orient_err[0]);
            for axis in 0..3 {
                assert!(
                    (orient_exact[1 + axis] - full_exact[CLOSURE + axis]).abs()
                        <= 1.0e-12 + orient_err[1 + axis]
                );
            }
        }

        let cross_apex = Chart::Cone(ConeChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            e1: Vector3::new(1.0, 0.0, 0.0),
            e2: Vector3::new(0.0, 1.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            rho0: 1.0,
            tau: -1.0,
            ratio: 1.0,
            h: 1.0,
        });
        assert!(
            analytic_inner_polynomial(&cross_apex, 0.5, [0.5, 1.5], false, |p| {
                density(p, origin)
            })
            .is_none()
        );
    }

    #[test]
    fn revolution_flux_matches_quadrature_in_both_frames() {
        use super::{orientation_density, revolution_orientation};
        use crate::canonical::surface::{Chart, SphereChart, TorusChart};
        use crate::quadrature::{integrate_point, RuleSpec, Target, GK15};
        use cadmpeg_ir::math::{Point3, Vector3};
        let origin = Point3::new(-2.0, 1.5, -0.5);
        let center = Point3::new(2.0, 0.5, 3.0);
        for handedness in [-1.0, 1.0] {
            let e1 = Vector3::new(1.0, 0.0, 0.0);
            let e2 = Vector3::new(0.0, handedness, 0.0);
            let axis = Vector3::new(0.0, 0.0, 1.0);
            for radius in [-1.5, 1.5] {
                let torus = |reversed| {
                    Chart::Torus(TorusChart {
                        center,
                        e1,
                        e2,
                        axis,
                        major: 4.0,
                        minor: radius,
                        sheet: None,
                        reversed,
                        horn: false,
                    })
                };
                for chart in [
                    Chart::Sphere(SphereChart {
                        center,
                        e1,
                        e2,
                        axis,
                        radius,
                    }),
                    torus(true),
                    torus(false),
                ] {
                    for [from, to] in [[0.1, 1.3], [1.3, 0.1], [-1.4, 0.8]] {
                        let u = 0.4;
                        let (values, _) =
                            revolution_orientation(&chart, u, [from, to], origin).unwrap();
                        let reference = integrate_point(
                            &mut |_| Ok(()),
                            &mut |v| {
                                Ok(orientation_density(
                                    &chart.closed_partials(u, v).unwrap(),
                                    origin,
                                ))
                            },
                            None,
                            [from, to],
                            &[],
                            &GK15,
                            RuleSpec::gk15(Target::inner([1.0; 4])),
                        )
                        .unwrap();
                        for (value, expected) in values.into_iter().zip(reference.value) {
                            assert!(
                                (value - expected).abs() <= 1.0e-13 * expected.abs(),
                                "{value} vs {expected}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn polynomial_flux_matches_adaptive_integration_across_trimmed_spans() {
        use super::{density, orientation_density, polynomial_inner, FLUX};
        use crate::budget::{PassAllowance, WorkProfile};
        use crate::cached_values::Placement;
        use crate::canonical::column::Column;
        use crate::canonical::surface::{Chart, NurbsChart};
        use crate::context::Eval;
        use crate::quadrature::{integrate_point, RuleSpec, Target, GK15};
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::topology::{BodyKind, Sense};
        let origin = Point3::new(-3.0, -5.0, -7.0);
        for degree in 1_u32..=6 {
            for rational in [false, true] {
                let mut builder = Builder::new();
                let axis = || {
                    (
                        degree,
                        (0..=degree)
                            .map(|_| 0.0)
                            .chain([0.4])
                            .chain((0..=degree).map(|_| 1.0))
                            .collect(),
                    )
                };
                let rows: Vec<Vec<_>> = (0..degree + 2)
                    .map(|i| {
                        (0..degree + 2)
                            .map(|j| {
                                let (x, y) = (f64::from(i), f64::from(j));
                                (
                                    [x, y, 2.0 + 0.25 * x + 0.5 * y + 0.03125 * x * y],
                                    if rational { 1.0 + x } else { 1.0 },
                                )
                            })
                            .collect()
                    })
                    .collect();
                let patch = builder.nurbs(axis(), axis(), &rows);
                builder.face(&patch, Sense::Forward, &[], false);
                let ir = builder.finish(BodyKind::Sheet);
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                    &ir.geometry.surfaces[0].geometry
                else {
                    panic!("expected spline")
                };
                let chart = Chart::Nurbs(NurbsChart::new(surface, Placement::identity()).unwrap());
                let ctx = service_context();
                let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
                let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
                let slice = pass.face_slice();
                let eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &slice,
                };
                for column in [
                    Column::new(&eval, &chart, 0.3).unwrap(),
                    Column::across(&eval, &chart, 0.3).unwrap(),
                ] {
                    for [from, to] in [[0.13, 0.87], [0.87, 0.13]] {
                        let orient = polynomial_inner(&column, &eval, [from, to], |p| {
                            orientation_density(p, origin)
                        })
                        .unwrap();
                        let solid =
                            polynomial_inner(&column, &eval, [from, to], |p| density(p, origin))
                                .unwrap();
                        assert_eq!(orient.is_some(), !rational && (2..=5).contains(&degree));
                        assert_eq!(solid.is_some(), !rational && degree <= 3);
                        if orient.is_none() && solid.is_none() {
                            continue;
                        }
                        let reference = integrate_point(
                            &mut |_| Ok(()),
                            &mut |v| Ok(density(&column.partials(&eval, v)?, origin)),
                            None,
                            [from, to],
                            &[0.4],
                            &GK15,
                            RuleSpec::gk15(Target::inner([1.0; FLUX])),
                        )
                        .unwrap();
                        let compare = |value: f64, index: usize| {
                            let expected = reference.value[index];
                            assert!(
                                (value - expected).abs() <= 1.0e-13 * expected.abs(),
                                "degree {degree}, component {index}, {value} vs {expected}"
                            );
                        };
                        if let Some((values, _)) = orient {
                            for (value, index) in
                                values
                                    .into_iter()
                                    .zip([VOLUME, CLOSURE, CLOSURE + 1, CLOSURE + 2])
                            {
                                compare(value, index);
                            }
                        }
                        if let Some((values, _)) = solid {
                            for (i, value) in values.into_iter().take(AREA_MOMENTS).enumerate() {
                                compare(value, i);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn gk7_first_rational_orientation_matches_gk15_within_1e12() {
        use super::{
            eval_gk15_orientation_panel, gk7_first_inner_orientation, orientation_inner_scales,
        };
        use crate::budget::{PassAllowance, WorkProfile};
        use crate::cached_values::Placement;
        use crate::canonical::column::Column;
        use crate::canonical::surface::{Chart, NurbsChart};
        use crate::context::Eval;
        use crate::quadrature::{integrate_panels, RuleSpec, Target, GK15};
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let w = std::f64::consts::FRAC_1_SQRT_2;
        let mut builder = Builder::new();
        let rows = vec![
            vec![
                ([1.0, 0.0, 0.0], 1.0),
                ([1.0, 1.0, 0.0], w),
                ([0.0, 1.0, 0.0], 1.0),
            ],
            vec![
                ([1.0, 0.0, 2.0], 1.0),
                ([1.0, 1.0, 2.0], w),
                ([0.0, 1.0, 2.0], 1.0),
            ],
        ];
        let surf_id = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        builder.face(&surf_id, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("expected nurbs");
        };
        let chart = Chart::Nurbs(NurbsChart::new(surface, Placement::identity()).unwrap());
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let origin = Point3::new(-1.0, -2.0, -3.0);
        let target = Target::inner(orientation_inner_scales(2.0, 4.0, 1.0));
        for along_u in [false, true] {
            let column = if along_u {
                Column::across(&eval, &chart, 0.35).unwrap()
            } else {
                Column::new(&eval, &chart, 0.35).unwrap()
            };
            for interval in [[0.0, 1.0], [1.0, 0.0], [0.15, 0.85]] {
                let (got, _) =
                    gk7_first_inner_orientation(&eval, &column, interval, &[], target, origin)
                        .unwrap();
                let mut charge = |u| eval.charge(u);
                let mut panel = |a, b| eval_gk15_orientation_panel(&eval, &column, a, b, origin);
                let want = integrate_panels(
                    &mut charge,
                    &mut panel,
                    interval[0],
                    interval[1],
                    &[],
                    &GK15,
                    RuleSpec::gk15(target),
                )
                .unwrap();
                for (k, (&got_k, &want_k)) in got.iter().zip(want.value.iter()).enumerate() {
                    let denom = want_k.abs().max(1.0);
                    assert!(
                        (got_k - want_k).abs() <= 1.0e-12 * denom,
                        "along_u={along_u} interval={interval:?} k={k}: got={got_k} want={want_k}",
                    );
                }
            }
        }
    }

    #[test]
    fn loop_flux_error_counts_boundary_swept_error() {
        use super::{FluxFrame, FLUX};
        use crate::budget::{PassAllowance, WorkProfile};
        use crate::cached_values::Placement;
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder, Frame};
        use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
        use cadmpeg_ir::math::{Point3, Vector3};
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let mut builder = Builder::new();
        let v0 = builder.vertex([1.0, 0.0, 0.0]);
        let v1 = builder.vertex([1.0, 0.0, 1.0]);
        let line_id = builder.line(&v0, &v1);
        let cyl_id = builder.cylinder(Frame::z_up([0.0, 0.0, 0.0]), 1.0);
        builder.face(
            &cyl_id,
            Sense::Forward,
            &[vec![(line_id.clone(), Sense::Forward)]],
            false,
        );
        let mut ir = builder.finish(BodyKind::Sheet);
        let curve_id = ir.geometry.edges[0].carrier.curve().cloned().unwrap();
        let curve = ir
            .geometry
            .curves
            .iter_mut()
            .find(|c| c.id == curve_id)
            .unwrap();
        // Line standing off the unit cylinder so Gauss-Newton inversion leaves a nonzero step.
        curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(0.99, 0.1, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ));
        let owners = crate::owners::Owners::new(&ir);
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let surface = owners.surface(cyl_id.as_str()).unwrap();
        let carrier =
            crate::canonical::Carrier::resolve_in(&owners, surface, Placement::identity()).unwrap();
        let chart = carrier.chart().unwrap();
        let edge = crate::edges::measure_edge(
            &eval,
            &owners,
            owners.edge(line_id.as_str()).unwrap(),
            &Ok(Placement::identity()),
            crate::context::Work::Row,
        )
        .unwrap();
        let curve_chart = std::sync::Arc::new(edge.curve.as_ref().unwrap().clone());
        let pieces = crate::boundary::piece::Piece::inverted(
            &eval,
            chart,
            &curve_chart,
            [0.0, 1.0],
            crate::boundary::piece::CoedgeUse {
                coedge: &ir.geometry.coedges[0],
                uv_source: crate::report::UvSource::InvertedEdgeCurve,
                alpha: 0.05,
            },
        )
        .unwrap();
        let resolved = crate::boundary::ResolvedLoop {
            kind: crate::boundary::LoopKind::Ring,
            pieces,
            net_shift: [0, 0],
            max_gap: 0.0,
            off_surface: 0.01,
            deviations: Vec::new(),
            directed: true,
            pcurve_order: Vec::new(),
        };
        let integrator = FluxFrame {
            chart,
            origin: Point3::new(0.0, 0.0, 0.0),
            scale: 1.0,
            reach: 2.0,
            active: [true; FLUX],
            exact_orientation: false,
            span_bases: None,
        };
        let area = crate::area::loop_integral(&eval, chart, &resolved, 0.0, 1.0).unwrap();
        let flux = integrator.loop_flux(&eval, &resolved, 0.0, None).unwrap();
        assert!(
            flux.error[VOLUME] > 0.0 && flux.error[VOLUME] >= area.error * (2.0 / 3.0),
            "expected boundary swept error in flux volume error, got {} (area error {})",
            flux.error[VOLUME],
            area.error
        );
    }
}
