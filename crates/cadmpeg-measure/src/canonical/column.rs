// SPDX-License-Identifier: Apache-2.0
//! A chart reduced to its `v`-isoline at one `u`, or to its `u`-isoline at
//! one `v`, for inner integrals along the isoline.

use std::cell::{Cell, RefCell};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonZeroReal;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::placement::Placement;
use super::surface::canal::CanalColumn;
use super::surface::{Chart, Partials, SecondPartials};
use crate::context::Eval;
use crate::failure::Measure;
use crate::report::PlacementClass;
use crate::tolerance::{ANALYTIC_INNER_ROUNDING_UNITS, DOMAIN_ROUNDOFF_RELATIVE};

/// The highest degree a column evaluates with stack basis buffers.
// resource-cap: MAX_COLUMN_DEGREE = N
const MAX_COLUMN_DEGREE: usize = 15;

/// Basis values of one degree, on the stack.
type Basis = [f64; MAX_COLUMN_DEGREE + 1];

/// A chart along its `v`-isoline at one `u`, or along its `u`-isoline at
/// one `v` when `along_u` is set.
pub(crate) struct Column<'a, 'ir> {
    chart: &'a Chart<'ir>,
    at: f64,
    along_u: bool,
    isoline: Option<Isoline<'a>>,
    canal: Option<CanalColumn>,
}

/// Contract short isolines without allocating a vector per quadrature node.
struct Controls {
    inline: [[f64; 4]; 4],
    len: usize,
    heap: Vec<[f64; 4]>,
}

impl Controls {
    fn new(count: usize) -> Self {
        Self {
            inline: [[0.0; 4]; 4],
            len: 0,
            heap: if count > 4 {
                Vec::with_capacity(count)
            } else {
                Vec::new()
            },
        }
    }

    fn push(&mut self, value: [f64; 4]) {
        if self.heap.capacity() == 0 {
            self.inline[self.len] = value;
            self.len += 1;
        } else {
            self.heap.push(value);
        }
    }
}

impl std::ops::Deref for Controls {
    type Target = [[f64; 4]];
    fn deref(&self) -> &Self::Target {
        if self.heap.is_empty() {
            &self.inline[..self.len]
        } else {
            &self.heap
        }
    }
}

/// A NURBS isoline in homogeneous form, with its `u`-partial.
struct Isoline<'a> {
    knots: &'a [f64],
    degree: usize,
    domain: [f64; 2],
    /// The poles contracted with the fixed parameter's basis values, along
    /// the isoline.
    controls: Controls,
    /// The poles contracted with the fixed parameter's basis derivatives.
    across: Controls,
    /// Starting global pole index stored in `controls[0]` / `across[0]`.
    pole_offset: usize,
    /// Total number of global poles along the isoline.
    pole_count: usize,
    /// Whether the isoline runs along `u`.
    along_u: bool,
    kind: ControlKind,
    twice_across: Option<Vec<[f64; 4]>>,
    offset_distance: Option<f64>,
    periodic: bool,
    placement: Placement,
    last_span: Cell<Option<usize>>,
    /// The power form of the last span a sample of degree at most three read.
    span_power: RefCell<Option<SpanPower>>,
    /// Optional chart-level precomputed span bases indexed by `span - degree`.
    span_bases: Option<&'a [Option<SpanBasis>]>,
}

/// How the contracted controls are evaluated and whether their point sum is bounded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ControlKind {
    Rational,
    PolynomialBounded,
    PolynomialUnbounded,
}

impl ControlKind {
    fn new(rational: bool, degree: usize, controls: &[[f64; 4]]) -> Self {
        if rational {
            Self::Rational
        } else if degree <= 5
            && controls.iter().all(|control| {
                control[..3]
                    .iter()
                    .all(|value| value.abs() <= f64::MAX / 16.0)
            })
        {
            Self::PolynomialBounded
        } else {
            Self::PolynomialUnbounded
        }
    }
}

impl<'a, 'ir> Column<'a, 'ir> {
    /// The column of `chart` at `u`.
    #[cfg(test)]
    pub(crate) fn new(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, u: f64) -> Measure<Self> {
        Self::new_with_bases(eval, chart, u, None)
    }

    /// The column of `chart` at `u`, reading precomputed span bases when available.
    pub(crate) fn new_with_bases(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        u: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
    ) -> Measure<Self> {
        Self::new_with_bases_in_range(eval, chart, u, span_bases, None)
    }

    /// The column of `chart` at `u`, restricting pole contraction to `range`
    /// when provided and reading precomputed span bases when available.
    pub(crate) fn new_with_bases_in_range(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        u: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Self> {
        let isoline = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() || nurbs.column_offset.is_some() => {
                Isoline::new(
                    eval,
                    nurbs.surface,
                    u,
                    nurbs.domain,
                    nurbs.placement,
                    nurbs.column_offset,
                    IsolineSlice { span_bases, range },
                )?
            }
            _ => None,
        };
        let canal = match chart {
            Chart::Canal(canal) => Some(canal.column(eval, u)?),
            _ => None,
        };
        Ok(Self {
            chart,
            at: u,
            along_u: false,
            isoline,
            canal,
        })
    }

    /// The `u`-isoline of a NURBS `chart` at `v`.
    #[cfg(test)]
    pub(crate) fn across(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, v: f64) -> Measure<Self> {
        Self::across_with_bases(eval, chart, v, None)
    }

    /// The `u`-isoline of a NURBS `chart` at `v`, reading precomputed span bases
    /// when available.
    pub(crate) fn across_with_bases(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        v: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
    ) -> Measure<Self> {
        Self::across_with_bases_in_range(eval, chart, v, span_bases, None)
    }

    /// The `u`-isoline of a NURBS `chart` at `v`, restricting pole contraction
    /// to `range` when provided and reading precomputed span bases when available.
    pub(crate) fn across_with_bases_in_range(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        v: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Self> {
        let isoline = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() && nurbs.column_offset.is_none() => {
                Isoline::across(
                    eval,
                    nurbs.surface,
                    v,
                    nurbs.domain,
                    nurbs.placement,
                    span_bases,
                    range,
                )?
            }
            _ => None,
        };
        Ok(Self {
            chart,
            at: v,
            along_u: true,
            isoline,
            canal: None,
        })
    }

    /// Whether this column represents a rational NURBS isoline without an offset.
    pub(crate) fn is_rational_nurbs(&self) -> bool {
        self.isoline.as_ref().is_some_and(|iso| {
            iso.kind == ControlKind::Rational && iso.twice_across.is_none() && iso.degree <= 3
        })
    }

    /// The point and first partials at `(u, s)`.
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Partials> {
        self.sample::<true>(eval, s)
    }

    /// The unnormalized surface normal at `(u, s)`.
    pub(crate) fn normal(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Vector3> {
        let partials = self.sample::<false>(eval, s)?;
        Ok(partials.du.cross(partials.dv))
    }

    /// Evaluate `|du × dv|` across `K` strictly ordered nodes inside one knot
    /// span with a single `SpanPower` borrow and a single `WorkBudget` charge.
    /// Returns `Ok(None)` without charging if the nodes span multiple spans,
    /// lack a usable power form, produce a non-finite output, or cannot afford
    /// the batch charge.
    pub(crate) fn sample_span_normals_norm<const K: usize>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
    ) -> Measure<Option<[f64; K]>> {
        let Some(isoline) = &self.isoline else {
            return Ok(None);
        };
        if isoline.twice_across.is_some() || isoline.degree > 3 {
            return Ok(None);
        }
        let [v0, v1] = isoline.domain;
        if K == 0 || xs[0] < v0 || xs[K - 1] > v1 {
            return Ok(None);
        }
        let Some(span) = isoline.span_for_interval(xs[0], xs[K - 1]) else {
            return Ok(None);
        };
        let batch_work = K * (isoline.degree + 1) * (isoline.degree + 2);
        if eval.work.remaining() < batch_work {
            return Ok(None);
        }
        let mut power_guard = isoline.span_power.borrow_mut();
        if power_guard.as_ref().is_none_or(|p| p.span != span) {
            *power_guard = Some(SpanPower::new(isoline, span));
        }
        let Some(power) = power_guard.as_ref().filter(|p| p.usable) else {
            return Ok(None);
        };
        let rational = isoline.kind == ControlKind::Rational;
        let Some(out) = power.sample_normals_norm(xs, rational, isoline.along_u) else {
            return Ok(None);
        };
        drop(power_guard);
        eval.charge(batch_work)?;
        Ok(Some(out))
    }

    /// Evaluate `Partials` across `xs` (ordered inside one knot span) with a
    /// single `SpanPower` borrow and a single `WorkBudget` charge.
    pub(crate) fn sample_span_partials_into(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64],
        out: &mut [Partials],
    ) -> Measure<bool> {
        let Some(isoline) = &self.isoline else {
            return Ok(false);
        };
        if isoline.twice_across.is_some()
            || isoline.degree > 3
            || xs.is_empty()
            || out.len() < xs.len()
        {
            return Ok(false);
        }
        let [v0, v1] = isoline.domain;
        if xs[0] < v0 || xs[xs.len() - 1] > v1 {
            return Ok(false);
        }
        let Some(span) = isoline.span_for_interval(xs[0], xs[xs.len() - 1]) else {
            return Ok(false);
        };
        let batch_work = xs.len() * (isoline.degree + 1) * (isoline.degree + 2);
        if eval.work.remaining() < batch_work {
            return Ok(false);
        }
        let mut power_guard = isoline.span_power.borrow_mut();
        if power_guard.as_ref().is_none_or(|p| p.span != span) {
            *power_guard = Some(SpanPower::new(isoline, span));
        }
        let Some(power) = power_guard.as_ref().filter(|p| p.usable) else {
            return Ok(false);
        };
        let rational = isoline.kind == ControlKind::Rational;
        let along_u = isoline.along_u;
        let len = xs.len();
        let batched = match len {
            2 => fill_span_partials_batch::<2>(power, xs, out, rational, along_u),
            3 => fill_span_partials_batch::<3>(power, xs, out, rational, along_u),
            4 => fill_span_partials_batch::<4>(power, xs, out, rational, along_u),
            5 => fill_span_partials_batch::<5>(power, xs, out, rational, along_u),
            6 => fill_span_partials_batch::<6>(power, xs, out, rational, along_u),
            7 => fill_span_partials_batch::<7>(power, xs, out, rational, along_u),
            8 => fill_span_partials_batch::<8>(power, xs, out, rational, along_u),
            15 => fill_span_partials_batch::<15>(power, xs, out, rational, along_u),
            _ => {
                let mut ok = true;
                for (slot, &s) in out[..len].iter_mut().zip(xs) {
                    let Some((point, along, across)) = power.sample(s, rational, true) else {
                        ok = false;
                        break;
                    };
                    let (du, dv) = if along_u {
                        (along, across)
                    } else {
                        (across, along)
                    };
                    *slot = Partials { point, du, dv };
                }
                ok
            }
        };
        if !batched {
            return Ok(false);
        }
        drop(power_guard);
        eval.charge(batch_work)?;
        Ok(true)
    }

    /// Evaluate `[d·(du×dv)/3, (du×dv).x, (du×dv).y, (du×dv).z]` across `K`
    /// ordered nodes inside one knot span with a single `SpanPower` borrow and
    /// a single `WorkBudget` charge.
    pub(crate) fn sample_span_orientation_flux<const K: usize>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
        origin: Point3,
    ) -> Measure<Option<[[f64; 4]; K]>> {
        let Some(isoline) = &self.isoline else {
            return Ok(None);
        };
        if isoline.twice_across.is_some() || isoline.degree > 3 || K == 0 {
            return Ok(None);
        }
        let [v0, v1] = isoline.domain;
        if xs[0] < v0 || xs[K - 1] > v1 {
            return Ok(None);
        }
        let Some(span) = isoline.span_for_interval(xs[0], xs[K - 1]) else {
            return Ok(None);
        };
        let batch_work = K * (isoline.degree + 1) * (isoline.degree + 2);
        if eval.work.remaining() < batch_work {
            return Ok(None);
        }
        let mut power_guard = isoline.span_power.borrow_mut();
        if power_guard.as_ref().is_none_or(|p| p.span != span) {
            *power_guard = Some(SpanPower::new(isoline, span));
        }
        let Some(power) = power_guard.as_ref().filter(|p| p.usable) else {
            return Ok(None);
        };
        let rational = isoline.kind == ControlKind::Rational;
        let Some(out) = power.sample_orientation_flux_batch(xs, rational, isoline.along_u, origin)
        else {
            return Ok(None);
        };
        drop(power_guard);
        eval.charge(batch_work)?;
        Ok(Some(out))
    }

    // With POINT false, only the returned derivatives are meaningful.
    fn sample<const POINT: bool>(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Partials> {
        if let (Some(column), Chart::Canal(canal)) = (&self.canal, self.chart) {
            return Ok(column.partials(canal, s));
        }
        if let Some(isoline) = &self.isoline {
            if let Some(partials) = isoline.partials::<POINT>(eval, s)? {
                return Ok(partials);
            }
        }
        if self.along_u {
            self.chart.partials(eval, s, self.at)
        } else {
            self.chart.partials(eval, self.at, s)
        }
    }

    /// Degree and span boundaries of a polynomial on its unwrapped domain.
    pub(crate) fn polynomial(&self, [from, to]: [f64; 2]) -> Option<(usize, &[f64])> {
        let iso = self.isoline.as_ref()?;
        let [lo, hi] = iso.domain;
        if iso.kind != ControlKind::PolynomialBounded
            || iso.offset_distance.is_some()
            || !(lo..=hi).contains(&from)
            || !(lo..=hi).contains(&to)
        {
            return None;
        }
        let knots = iso.knots.get(iso.degree..=iso.pole_count)?;
        if *knots.first()? > from.min(to) || *knots.last()? < from.max(to) {
            return None;
        }
        Some((iso.degree, knots))
    }

    /// The isoline as affine spans, when it is a degree-one NURBS isoline
    /// whose weight lane does not vary along it.
    pub(crate) fn affine(&self, eval: &Eval<'_, '_>) -> Measure<Option<AffineColumn<'_, '_>>> {
        let Some(isoline) = &self.isoline else {
            return Ok(None);
        };
        if isoline.degree != 1
            || isoline.twice_across.is_some()
            || isoline.offset_distance.is_some()
        {
            return Ok(None);
        }
        // Account for the span scan even when a later span requires quadrature.
        eval.charge(isoline.pole_count)?;
        Ok(Some(AffineColumn { isoline }))
    }
}

/// `value` in `[low, high]`, read at the nearer end when it lies outside by
/// no more than the domain roundoff; `None` farther out.
fn in_domain(value: f64, [low, high]: [f64; 2]) -> Option<f64> {
    let slack = DOMAIN_ROUNDOFF_RELATIVE * (high - low).abs().max(1.0);
    if (low..=high).contains(&value) {
        Some(value)
    } else if value < low && low - value <= slack {
        Some(low)
    } else if value > high && value - high <= slack {
        Some(high)
    } else {
        None
    }
}

fn fill_span_partials_batch<const K: usize>(
    power: &SpanPower,
    xs: &[f64],
    out: &mut [Partials],
    rational: bool,
    along_u: bool,
) -> bool {
    let Ok(batch_xs): Result<[f64; K], _> = xs.try_into() else {
        return false;
    };
    let Some((points, alongs, acrosses)) = power.sample_batch(&batch_xs, rational, true) else {
        return false;
    };
    for i in 0..K {
        let (du, dv) = if along_u {
            (alongs[i], acrosses[i])
        } else {
            (acrosses[i], alongs[i])
        };
        out[i] = Partials {
            point: points[i],
            du,
            dv,
        };
    }
    true
}

/// Inclusive contracted pole range `[lo, hi]` covering `interval`, falling
/// back to `[0, count - 1]` when absent, periodic, or outside `domain`.
fn contracted_pole_range(
    knots: &[f64],
    degree: usize,
    count: usize,
    domain: [f64; 2],
    periodic: bool,
    interval: Option<[f64; 2]>,
) -> (usize, usize) {
    let full = (0, if count > 0 { count - 1 } else { 0 });
    let Some([a, b]) = interval else {
        return full;
    };
    if periodic || count == 0 || !a.is_finite() || !b.is_finite() {
        return full;
    }
    let [d0, d1] = domain;
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    if low < d0 || high > d1 {
        return full;
    }
    let (Some(s_lo), Some(s_hi)) = (
        span(knots, degree, count, low),
        span(knots, degree, count, high),
    ) else {
        return full;
    };
    let Some(j_lo) = s_lo.checked_sub(degree) else {
        return full;
    };
    let j_hi = s_hi.min(count - 1);
    if j_lo <= j_hi && j_hi < count {
        (j_lo, j_hi)
    } else {
        full
    }
}

#[derive(Clone, Copy)]
struct IsolineSlice<'a> {
    span_bases: Option<&'a [Option<SpanBasis>]>,
    range: Option<[f64; 2]>,
}

impl<'a> Isoline<'a> {
    fn control_index(&self, global: usize) -> Option<usize> {
        global
            .checked_sub(self.pole_offset)
            .filter(|&i| i < self.controls.len())
    }

    fn new(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        u: f64,
        [[u0, u1], v]: [[f64; 2]; 2],
        placement: Placement,
        offset_distance: Option<f64>,
        slice: IsolineSlice<'a>,
    ) -> Measure<Option<Self>> {
        let IsolineSlice { span_bases, range } = slice;
        let u = if surface.u_periodic() && !(u0..=u1).contains(&u) {
            u0 + (u - u0).rem_euclid(u1 - u0)
        } else {
            u
        };
        let Some(u) = in_domain(u, [u0, u1]) else {
            return Ok(None);
        };
        let (Ok(u_degree), Ok(v_degree)) = (
            usize::try_from(surface.u_degree()),
            usize::try_from(surface.v_degree()),
        ) else {
            return Ok(None);
        };
        if u_degree > MAX_COLUMN_DEGREE || v_degree > MAX_COLUMN_DEGREE {
            return Ok(None);
        }
        let u_knots = surface.u_knots().as_slice();
        let (u_count, v_count) = (surface.u_count(), surface.v_count());
        let Some(span) = span(u_knots, u_degree, u_count, u) else {
            return Ok(None);
        };
        let mut values: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        let mut slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        if !basis(u_knots, u_degree, span, u, &mut values, &mut slopes) {
            return Ok(None);
        }
        let mut curvatures: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        if offset_distance.is_some() && !second_basis(u_knots, u_degree, span, u, &mut curvatures) {
            return Ok(None);
        }
        let work = v_count
            .checked_add(u_degree + 1)
            .and_then(|n| n.checked_mul(u_degree + 1))
            .and_then(|n| n.checked_mul(if offset_distance.is_some() { 3 } else { 1 }))
            .ok_or_else(|| eval.work.exhaustion())?;
        eval.charge(work)?;
        let (j_lo, j_hi) = contracted_pole_range(
            surface.v_knots().as_slice(),
            v_degree,
            v_count,
            v,
            surface.v_periodic(),
            range,
        );
        let span_len = j_hi - j_lo + 1;
        let mut controls = Controls::new(span_len);
        let mut across = Controls::new(span_len);
        let mut twice_across = offset_distance.map(|_| Vec::with_capacity(span_len));
        let u_start = span - u_degree;
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                let Some(active_rows) = rows.get(u_start..=span) else {
                    return Ok(None);
                };
                if active_rows.iter().any(|row| row.len() < v_count) {
                    return Ok(None);
                }
                if let Some(twice_across) = &mut twice_across {
                    for j in j_lo..=j_hi {
                        let mut control = [0.0; 4];
                        let mut partial = [0.0; 4];
                        let mut second = [0.0; 4];
                        for (r, row) in active_rows.iter().enumerate() {
                            let pole = row[j].get();
                            let homogeneous = [pole.x, pole.y, pole.z, 1.0];
                            let val = values[r];
                            let slp = slopes[r];
                            let crv = curvatures[r];
                            for lane in 0..4 {
                                control[lane] += val * homogeneous[lane];
                                partial[lane] += slp * homogeneous[lane];
                                second[lane] += crv * homogeneous[lane];
                            }
                        }
                        controls.push(control);
                        across.push(partial);
                        twice_across.push(second);
                    }
                } else {
                    for j in j_lo..=j_hi {
                        let mut control = [0.0, 0.0, 0.0, 1.0];
                        let mut partial = [0.0; 4];
                        for (r, row) in active_rows.iter().enumerate() {
                            let pole = row[j].get();
                            let val = values[r];
                            let slp = slopes[r];
                            control[0] += val * pole.x;
                            control[1] += val * pole.y;
                            control[2] += val * pole.z;
                            partial[0] += slp * pole.x;
                            partial[1] += slp * pole.y;
                            partial[2] += slp * pole.z;
                        }
                        controls.push(control);
                        across.push(partial);
                    }
                }
            }
            NurbsPoleGrid::Rational { rows } => {
                let Some(active_rows) = rows.get(u_start..=span) else {
                    return Ok(None);
                };
                if active_rows.iter().any(|row| row.len() < v_count) {
                    return Ok(None);
                }
                if let Some(twice_across) = &mut twice_across {
                    for j in j_lo..=j_hi {
                        let mut control = [0.0; 4];
                        let mut partial = [0.0; 4];
                        let mut second = [0.0; 4];
                        for (r, row) in active_rows.iter().enumerate() {
                            let pole = &row[j];
                            let weight = pole.weight.get();
                            let p = pole.point.get();
                            let homogeneous = [p.x * weight, p.y * weight, p.z * weight, weight];
                            let val = values[r];
                            let slp = slopes[r];
                            let crv = curvatures[r];
                            for lane in 0..4 {
                                control[lane] += val * homogeneous[lane];
                                partial[lane] += slp * homogeneous[lane];
                                second[lane] += crv * homogeneous[lane];
                            }
                        }
                        controls.push(control);
                        across.push(partial);
                        twice_across.push(second);
                    }
                } else {
                    for j in j_lo..=j_hi {
                        let mut control = [0.0; 4];
                        let mut partial = [0.0; 4];
                        for (r, row) in active_rows.iter().enumerate() {
                            let pole = &row[j];
                            let weight = pole.weight.get();
                            let p = pole.point.get();
                            let homogeneous = [p.x * weight, p.y * weight, p.z * weight, weight];
                            let val = values[r];
                            let slp = slopes[r];
                            for lane in 0..4 {
                                control[lane] += val * homogeneous[lane];
                                partial[lane] += slp * homogeneous[lane];
                            }
                        }
                        controls.push(control);
                        across.push(partial);
                    }
                }
            }
        }
        let kind = ControlKind::new(rational, v_degree, &controls);
        Ok(Some(Self {
            knots: surface.v_knots().as_slice(),
            degree: v_degree,
            domain: v,
            controls,
            across,
            pole_offset: j_lo,
            pole_count: v_count,
            along_u: false,
            kind,
            twice_across,
            offset_distance,
            periodic: surface.v_periodic(),
            placement,
            last_span: Cell::new(None),
            span_power: RefCell::new(None),
            span_bases,
        }))
    }

    /// The `u`-isoline at `v` of a surface with no offset.
    fn across(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        v: f64,
        [u, [v0, v1]]: [[f64; 2]; 2],
        placement: Placement,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Option<Self>> {
        let v = if surface.v_periodic() && !(v0..=v1).contains(&v) {
            v0 + (v - v0).rem_euclid(v1 - v0)
        } else {
            v
        };
        if !(v0..=v1).contains(&v) {
            return Ok(None);
        }
        let (Ok(u_degree), Ok(v_degree)) = (
            usize::try_from(surface.u_degree()),
            usize::try_from(surface.v_degree()),
        ) else {
            return Ok(None);
        };
        if u_degree > MAX_COLUMN_DEGREE || v_degree > MAX_COLUMN_DEGREE {
            return Ok(None);
        }
        let v_knots = surface.v_knots().as_slice();
        let (u_count, v_count) = (surface.u_count(), surface.v_count());
        let Some(span) = span(v_knots, v_degree, v_count, v) else {
            return Ok(None);
        };
        let mut values: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        let mut slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        if !basis(v_knots, v_degree, span, v, &mut values, &mut slopes) {
            return Ok(None);
        }
        let work = u_count
            .checked_add(v_degree + 1)
            .and_then(|n| n.checked_mul(v_degree + 1))
            .ok_or_else(|| eval.work.exhaustion())?;
        eval.charge(work)?;
        let (i_lo, i_hi) = contracted_pole_range(
            surface.u_knots().as_slice(),
            u_degree,
            u_count,
            u,
            surface.u_periodic(),
            range,
        );
        let span_len = i_hi - i_lo + 1;
        let mut controls = Controls::new(span_len);
        let mut across = Controls::new(span_len);
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        if rational {
            for i in i_lo..=i_hi {
                let mut control = [0.0; 4];
                let mut partial = [0.0; 4];
                for r in 0..=v_degree {
                    let column = span + r - v_degree;
                    let Some(pole) = surface.pole(i, column) else {
                        return Ok(None);
                    };
                    let weight = surface.weight(i, column).map_or(1.0, NonZeroReal::get);
                    let pole = pole.get();
                    let homogeneous = [pole.x * weight, pole.y * weight, pole.z * weight, weight];
                    for lane in 0..4 {
                        control[lane] += values[r] * homogeneous[lane];
                        partial[lane] += slopes[r] * homogeneous[lane];
                    }
                }
                controls.push(control);
                across.push(partial);
            }
        } else {
            for i in i_lo..=i_hi {
                let mut control = [0.0, 0.0, 0.0, 1.0];
                let mut partial = [0.0; 4];
                for r in 0..=v_degree {
                    let column = span + r - v_degree;
                    let Some(pole) = surface.pole(i, column) else {
                        return Ok(None);
                    };
                    let pole = pole.get();
                    let val = values[r];
                    let slp = slopes[r];
                    control[0] += val * pole.x;
                    control[1] += val * pole.y;
                    control[2] += val * pole.z;
                    partial[0] += slp * pole.x;
                    partial[1] += slp * pole.y;
                    partial[2] += slp * pole.z;
                }
                controls.push(control);
                across.push(partial);
            }
        }
        let kind = ControlKind::new(rational, u_degree, &controls);
        Ok(Some(Self {
            knots: surface.u_knots().as_slice(),
            degree: u_degree,
            domain: u,
            controls,
            across,
            pole_offset: i_lo,
            pole_count: u_count,
            along_u: true,
            kind,
            twice_across: None,
            offset_distance: None,
            periodic: surface.u_periodic(),
            placement,
            last_span: Cell::new(None),
            span_power: RefCell::new(None),
            span_bases,
        }))
    }

    fn span_for_interval(&self, first: f64, last: f64) -> Option<usize> {
        let cached = self.last_span.get().filter(|&i| {
            self.knots
                .get(i)
                .zip(self.knots.get(i + 1))
                .is_some_and(|(&low, &high)| low <= first && first < high)
        });
        let found = if let Some(found) = cached {
            found
        } else {
            let found = span(self.knots, self.degree, self.pole_count, first)?;
            self.last_span.set(Some(found));
            found
        };
        let high = *self.knots.get(found + 1)?;
        (last < high
            || (last == first
                && span(self.knots, self.degree, self.pole_count, last) == Some(found)))
        .then_some(found)
    }

    /// The placed point and first partials at `s` in `span` from the span's
    /// power form, with the charge of the basis evaluation they replace.
    /// `None`, with nothing charged, where the span has no power form or a
    /// lane of the sample is not finite.
    fn span_partials<const POINT: bool>(
        &self,
        eval: &Eval<'_, '_>,
        span: usize,
        s: f64,
    ) -> Measure<Option<Partials>> {
        let mut power = self.span_power.borrow_mut();
        if power.as_ref().is_none_or(|power| power.span != span) {
            *power = Some(SpanPower::new(self, span));
        }
        let Some(power) = power.as_ref().filter(|power| power.usable) else {
            return Ok(None);
        };
        let need_point = POINT || self.kind != ControlKind::PolynomialBounded;
        let Some((point, along, across)) =
            power.sample(s, self.kind == ControlKind::Rational, need_point)
        else {
            return Ok(None);
        };
        eval.charge((self.degree + 1) * (self.degree + 2))?;
        let (du, dv) = if self.along_u {
            (along, across)
        } else {
            (across, along)
        };
        Ok(Some(Partials { point, du, dv }))
    }

    /// The point and first partials at `s`, or `None` outside the domain or
    /// where the isoline has no finite value.
    fn partials<const POINT: bool>(
        &self,
        eval: &Eval<'_, '_>,
        s: f64,
    ) -> Measure<Option<Partials>> {
        let [v0, v1] = self.domain;
        let s = if self.periodic && !(v0..=v1).contains(&s) {
            v0 + (s - v0).rem_euclid(v1 - v0)
        } else {
            s
        };
        let Some(s) = in_domain(s, [v0, v1]) else {
            return Ok(None);
        };
        let cached = self.last_span.get().filter(|&i| {
            self.knots
                .get(i)
                .zip(self.knots.get(i + 1))
                .is_some_and(|(&low, &high)| low <= s && s < high)
        });
        let span = if let Some(span) = cached {
            span
        } else {
            let Some(span) = span(self.knots, self.degree, self.pole_count, s) else {
                return Ok(None);
            };
            self.last_span.set(Some(span));
            span
        };
        let Some(base) = self.control_index(span - self.degree) else {
            return Ok(None);
        };
        if base + self.degree >= self.controls.len() {
            return Ok(None);
        }
        if self.twice_across.is_none() && self.degree <= 3 {
            if let Some(partials) = self.span_partials::<POINT>(eval, span, s)? {
                return Ok(Some(partials));
            }
            let mut values = [0.0; 4];
            let mut slopes = [0.0; 4];
            if !basis(self.knots, self.degree, span, s, &mut values, &mut slopes) {
                return Ok(None);
            }
            eval.charge((self.degree + 1) * (self.degree + 2))?;
            if self.kind != ControlKind::Rational {
                // Four basis terms, each at most two in magnitude, cannot
                // overflow a sum of controls bounded by MAX/16.
                let need_point = POINT
                    || self.kind != ControlKind::PolynomialBounded
                    || values[..=self.degree].iter().any(|value| value.abs() > 2.0);
                let mut point = [0.0; 3];
                let mut along = [0.0; 3];
                let mut across = [0.0; 3];
                for r in 0..=self.degree {
                    let control = self.controls[base + r];
                    let partial = self.across[base + r];
                    let val = values[r];
                    let slp = slopes[r];
                    if need_point {
                        point[0] += val * control[0];
                        point[1] += val * control[1];
                        point[2] += val * control[2];
                    }
                    along[0] += slp * control[0];
                    along[1] += slp * control[1];
                    along[2] += slp * control[2];
                    across[0] += val * partial[0];
                    across[1] += val * partial[1];
                    across[2] += val * partial[2];
                }
                let at = Point3::new(point[0], point[1], point[2]);
                let along_v = Vector3::new(along[0], along[1], along[2]);
                let across_v = Vector3::new(across[0], across[1], across[2]);
                let (du, dv) = if self.along_u {
                    (along_v, across_v)
                } else {
                    (across_v, along_v)
                };
                if !(at.is_finite() && du.is_finite() && dv.is_finite()) {
                    return Ok(None);
                }
                return Ok(Some(Partials {
                    point: if POINT { self.placement.point(at) } else { at },
                    du: self.placement.vector(du),
                    dv: self.placement.vector(dv),
                }));
            }
            let mut point = [0.0; 4];
            let mut along = [0.0; 4];
            let mut across = [0.0; 4];
            for r in 0..=self.degree {
                let control = self.controls[base + r];
                let partial = self.across[base + r];
                let val = values[r];
                let slp = slopes[r];
                for lane in 0..4 {
                    point[lane] += val * control[lane];
                    along[lane] += slp * control[lane];
                    across[lane] += val * partial[lane];
                }
            }
            let weight = point[3];
            if !(weight.is_finite() && weight != 0.0) {
                return Ok(None);
            }
            let at = Point3::new(point[0] / weight, point[1] / weight, point[2] / weight);
            let derivative = |lanes: [f64; 4]| {
                Vector3::new(
                    (lanes[0] - at.x * lanes[3]) / weight,
                    (lanes[1] - at.y * lanes[3]) / weight,
                    (lanes[2] - at.z * lanes[3]) / weight,
                )
            };
            let (du, dv) = if self.along_u {
                (derivative(along), derivative(across))
            } else {
                (derivative(across), derivative(along))
            };
            if !(at.is_finite() && du.is_finite() && dv.is_finite()) {
                return Ok(None);
            }
            return Ok(Some(Partials {
                point: if POINT { self.placement.point(at) } else { at },
                du: self.placement.vector(du),
                dv: self.placement.vector(dv),
            }));
        }
        let mut values: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        let mut slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
        if !basis(self.knots, self.degree, span, s, &mut values, &mut slopes) {
            return Ok(None);
        }
        eval.charge(
            (self.degree + 1)
                * (self.degree + 2)
                * if self.offset_distance.is_some() { 3 } else { 1 },
        )?;
        let mut point = [0.0; 4];
        let mut along = [0.0; 4];
        let mut across = [0.0; 4];
        let mut uu = [0.0; 4];
        let mut uv = [0.0; 4];
        let mut vv = [0.0; 4];
        if let Some(twice_across) = &self.twice_across {
            let mut curvatures: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
            if !second_basis(self.knots, self.degree, span, s, &mut curvatures) {
                return Ok(None);
            }
            for r in 0..=self.degree {
                let index = base + r;
                let (control, partial) = (self.controls[index], self.across[index]);
                let second = twice_across[index];
                let val = values[r];
                let slp = slopes[r];
                let crv = curvatures[r];
                for lane in 0..4 {
                    point[lane] += val * control[lane];
                    along[lane] += slp * control[lane];
                    across[lane] += val * partial[lane];
                    uu[lane] += val * second[lane];
                    uv[lane] += slp * partial[lane];
                    vv[lane] += crv * control[lane];
                }
            }
        } else {
            for r in 0..=self.degree {
                let index = base + r;
                let (control, partial) = (self.controls[index], self.across[index]);
                let val = values[r];
                let slp = slopes[r];
                for lane in 0..4 {
                    point[lane] += val * control[lane];
                    along[lane] += slp * control[lane];
                    across[lane] += val * partial[lane];
                }
            }
        }
        let weight = point[3];
        if !(weight.is_finite() && weight != 0.0) {
            return Ok(None);
        }
        let at = Point3::new(point[0] / weight, point[1] / weight, point[2] / weight);
        let derivative = |lanes: [f64; 4]| {
            Vector3::new(
                (lanes[0] - at.x * lanes[3]) / weight,
                (lanes[1] - at.y * lanes[3]) / weight,
                (lanes[2] - at.z * lanes[3]) / weight,
            )
        };
        let (mut at, mut du, mut dv) = if self.along_u {
            (at, derivative(along), derivative(across))
        } else {
            (at, derivative(across), derivative(along))
        };
        if let Some(distance) = self.offset_distance {
            let second = |lanes: [f64; 4], a: Vector3, wa: f64, b: Vector3, wb: f64| {
                Vector3::new(
                    (lanes[0] - at.x * lanes[3] - a.x * wa - b.x * wb) / weight,
                    (lanes[1] - at.y * lanes[3] - a.y * wa - b.y * wb) / weight,
                    (lanes[2] - at.z * lanes[3] - a.z * wa - b.z * wb) / weight,
                )
            };
            let (Some(point), Some(du_finite), Some(dv_finite)) = (
                FinitePoint3::new(at),
                FiniteVector3::new(du),
                FiniteVector3::new(dv),
            ) else {
                return Ok(None);
            };
            let Some(duu) = FiniteVector3::new(second(uu, du, across[3], du, across[3])) else {
                return Ok(None);
            };
            let Some(duv) = FiniteVector3::new(second(uv, du, along[3], dv, across[3])) else {
                return Ok(None);
            };
            let Some(dvv) = FiniteVector3::new(second(vv, dv, along[3], dv, along[3])) else {
                return Ok(None);
            };
            let support = cadmpeg_ir::eval::SurfaceSecondPartials {
                point,
                du: du_finite,
                dv: dv_finite,
                duu,
                duv,
                dvv,
            };
            let offset = match cadmpeg_ir::eval::offset_surface_partials(support, distance) {
                Ok(offset) => offset,
                Err(cadmpeg_ir::eval::EvaluationFailure::ResourceLimit(limit)) => {
                    return Err(limit.into())
                }
                Err(cadmpeg_ir::eval::EvaluationFailure::WorkExhausted) => {
                    return Err(eval.work.exhaustion())
                }
                Err(
                    cadmpeg_ir::eval::EvaluationFailure::NoValue
                    | cadmpeg_ir::eval::EvaluationFailure::NonFinite(_),
                ) => return Ok(None),
            };
            at = offset.point.get();
            du = offset.du.get();
            dv = offset.dv.get();
        }
        let finite =
            |vector: Vector3| vector.x.is_finite() && vector.y.is_finite() && vector.z.is_finite();
        if !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite() && finite(du) && finite(dv)) {
            return Ok(None);
        }
        Ok(Some(Partials {
            point: if POINT { self.placement.point(at) } else { at },
            du: self.placement.vector(du),
            dv: self.placement.vector(dv),
        }))
    }
}

/// An isoline of degree at most three over one knot span, in power form in
/// the span fraction `(s - low) / (high - low)` and placed.
///
/// The lanes are taken less a reference point, the dehomogenized control
/// that starts the span, so the coefficients scale with the span and not
/// with its distance from the origin.
#[derive(Clone, Copy)]
struct SpanPower {
    span: usize,
    /// Whether the span's knots and coefficients admit the power form.
    usable: bool,
    degree: u8,
    low: f64,
    /// The reciprocal of the span's width.
    scale: f64,
    /// The placed reference point.
    reference: [f64; 3],
    /// The coefficients of the controls less the reference, lowest power
    /// first, by lane.
    point: [[f64; 4]; 4],
    /// The coefficients of the derivative of [`Self::point`] in `s`.
    along: [[f64; 4]; 3],
    /// The coefficients of the partials across the isoline less the
    /// reference.
    across: [[f64; 4]; 4],
}

/// The largest power coefficient of a basis function the power form
/// accepts; larger ones come from knots too uneven for it.
const SPAN_POWER_COEFFICIENT_LIMIT: f64 = 65_536.0;

/// The span widths and knot magnitudes the power form accepts, so that
/// every basis value and slope it replaces is finite.
const SPAN_POWER_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 500) << 52),
    f64::from_bits((1023 + 500) << 52),
];

/// The B-spline basis functions of a span, in power form in the span
/// fraction, by function.
pub(crate) type SpanBasis = [[f64; 4]; 4];

/// Precompute the span bases for every non-empty knot span `degree..count`,
/// indexed by `span - degree`, when `degree <= 3`.
pub(crate) fn span_basis_table(
    knots: &[f64],
    degree: usize,
    count: usize,
) -> Option<Vec<Option<SpanBasis>>> {
    if degree > 3 || count <= degree {
        return None;
    }
    let mut table = Vec::with_capacity(count - degree);
    for span in degree..count {
        let basis = if knots
            .get(span)
            .zip(knots.get(span + 1))
            .is_some_and(|(low, high)| low < high)
        {
            span_basis_of(knots, degree, span)
        } else {
            None
        };
        table.push(basis);
    }
    Some(table)
}

/// The knots a span basis of degree at most three reads, by bits, with the
/// degree, as the key of [`SPAN_BASES`].
type SpanKnots = [u64; 7];

/// One entry of [`SPAN_BASES`]: the knots and the basis they give.
type SpanBasisSlot = Option<(SpanKnots, Option<SpanBasis>)>;

/// Entries of the per-thread cache of span bases.
const SPAN_BASIS_SLOTS: usize = 64;

thread_local! {
    /// The span bases formed last on this thread, by a hash of their knots.
    /// Every isoline of a chart along one direction reads the same knots,
    /// so their spans share these bases.
    static SPAN_BASES: RefCell<[SpanBasisSlot; SPAN_BASIS_SLOTS]> =
        const { RefCell::new([None; SPAN_BASIS_SLOTS]) };
}

/// The basis of `span` of `degree` in power form in the fraction
/// `(s - knots[span]) / (knots[span + 1] - knots[span])`, or `None` where
/// the knots are too extreme or too uneven for the power form.
fn span_basis(knots: &[f64], degree: usize, span: usize) -> Option<SpanBasis> {
    if degree > 3 {
        return None;
    }
    let first = span.checked_sub(degree.max(1) - 1)?;
    let local = knots.get(first..=span + degree.max(1))?;
    let mut key: SpanKnots = [0; 7];
    key[6] = u64::try_from(degree).ok()?;
    for (slot, knot) in key.iter_mut().zip(local) {
        *slot = knot.to_bits();
    }
    let hash = key.iter().fold(0_u64, |hash, word| {
        // wrapping-exception: a cache slot hash mixes modulo 2^64
        (hash.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95)
    });
    let slot = usize::try_from(hash >> 58).ok()? % SPAN_BASIS_SLOTS;
    SPAN_BASES.with(|bases| {
        let mut bases = bases.borrow_mut();
        if let Some((known, basis)) = bases[slot] {
            if known == key {
                return basis;
            }
        }
        let basis = span_basis_of(knots, degree, span);
        bases[slot] = Some((key, basis));
        basis
    })
}

fn span_basis_of(knots: &[f64], degree: usize, span: usize) -> Option<SpanBasis> {
    let in_range = |value: f64| {
        value == 0.0 || (SPAN_POWER_RANGE[0]..=SPAN_POWER_RANGE[1]).contains(&value.abs())
    };
    let first = span.checked_sub(degree.max(1) - 1)?;
    let local = knots.get(first..=span + degree.max(1))?;
    let (low, high) = (knots[span], knots[span + 1]);
    let width = high - low;
    let admitted = local.iter().all(|&knot| knot.is_finite() && in_range(knot));
    if !(admitted && width > 0.0 && in_range(width)) {
        return None;
    }
    let scale = 1.0 / width;
    let fraction = |index: usize| (knots[index] - low) * scale;
    let mut basis: SpanBasis = [[0.0; 4]; 4];
    basis[0][0] = 1.0;
    for j in 1..=degree {
        let mut saved = [0.0; 4];
        for r in 0..j {
            let denominator = (knots[span + r + 1] - knots[span + 1 - j + r]) * scale;
            let ratio = if denominator == 0.0 {
                [0.0; 4]
            } else {
                let inverse = 1.0 / denominator;
                basis[r].map(|coefficient| coefficient * inverse)
            };
            // The basis times `fraction(span + r + 1) - τ` joins the
            // saved term; the saved term is the basis times
            // `τ - fraction(span + 1 - j + r)`.
            let (right, left) = (fraction(span + r + 1), fraction(span + 1 - j + r));
            let mut next = saved;
            for power in 0..4 {
                next[power] += right * ratio[power];
                saved[power] = -left * ratio[power];
                if power > 0 {
                    next[power] -= ratio[power - 1];
                    saved[power] += ratio[power - 1];
                }
            }
            basis[r] = next;
        }
        basis[j] = saved;
    }
    basis
        .iter()
        .flatten()
        .all(|value| value.is_finite() && value.abs() <= SPAN_POWER_COEFFICIENT_LIMIT)
        .then_some(basis)
}

impl SpanPower {
    fn unusable(span: usize) -> Self {
        Self {
            span,
            usable: false,
            degree: 3,
            low: 0.0,
            scale: 0.0,
            reference: [0.0; 3],
            point: [[0.0; 4]; 4],
            along: [[0.0; 4]; 3],
            across: [[0.0; 4]; 4],
        }
    }

    fn new(isoline: &Isoline<'_>, span: usize) -> Self {
        Self::of(isoline, span).unwrap_or_else(|| Self::unusable(span))
    }

    fn of(isoline: &Isoline<'_>, span: usize) -> Option<Self> {
        let Isoline {
            knots,
            degree,
            controls,
            across,
            placement,
            span_bases,
            ..
        } = isoline;
        let (degree, placement) = (*degree, *placement);
        let rational = isoline.kind == ControlKind::Rational;
        let (low, high) = (*knots.get(span)?, *knots.get(span + 1)?);
        let basis = match span_bases
            .and_then(|table| span.checked_sub(degree).and_then(|idx| table.get(idx)))
        {
            Some(cached) => (*cached)?,
            None => span_basis(knots, degree, span)?,
        };
        let scale = 1.0 / (high - low);
        let base = span.checked_sub(degree)?.checked_sub(isoline.pole_offset)?;
        let start = *controls.get(base)?;
        let reference = if rational {
            let weight = start[3];
            if !weight.is_normal() {
                return None;
            }
            [start[0] / weight, start[1] / weight, start[2] / weight]
        } else {
            [start[0], start[1], start[2]]
        };
        let mut point = [[0.0; 4]; 4];
        let mut partial = [[0.0; 4]; 4];
        if rational {
            // Homogeneous lanes less the reference point at their weight.
            let less_reference = |lanes: [f64; 4], weight: f64| {
                [
                    lanes[0] - weight * reference[0],
                    lanes[1] - weight * reference[1],
                    lanes[2] - weight * reference[2],
                    lanes[3],
                ]
            };
            for (r, basis) in basis.iter().enumerate().take(degree + 1) {
                let control = *controls.get(base + r)?;
                let control = less_reference(control, control[3]);
                let across = *across.get(base + r)?;
                let across = less_reference(across, across[3]);
                for power in 0..=degree {
                    let coefficient = basis[power];
                    for lane in 0..4 {
                        point[power][lane] += coefficient * control[lane];
                        partial[power][lane] += coefficient * across[lane];
                    }
                }
            }
        } else {
            for (r, basis) in basis.iter().enumerate().take(degree + 1) {
                let control = *controls.get(base + r)?;
                let c0 = control[0] - reference[0];
                let c1 = control[1] - reference[1];
                let c2 = control[2] - reference[2];
                let across = *across.get(base + r)?;
                for power in 0..=degree {
                    let coefficient = basis[power];
                    point[power][0] += coefficient * c0;
                    point[power][1] += coefficient * c1;
                    point[power][2] += coefficient * c2;
                    partial[power][0] += coefficient * across[0];
                    partial[power][1] += coefficient * across[1];
                    partial[power][2] += coefficient * across[2];
                }
            }
        }
        if placement.class != PlacementClass::Identity {
            let place = |lanes: &mut [f64; 4]| {
                let vector = placement.vector(Vector3::new(lanes[0], lanes[1], lanes[2]));
                lanes[..3].copy_from_slice(&[vector.x, vector.y, vector.z]);
            };
            for power in 0..=degree {
                place(&mut point[power]);
                place(&mut partial[power]);
            }
        }
        let mut along = [[0.0; 4]; 3];
        if rational {
            for power in 0..degree {
                let order = f64_from_index(power + 1)? * scale;
                for lane in 0..4 {
                    along[power][lane] = order * point[power + 1][lane];
                }
            }
        } else {
            for power in 0..degree {
                let order = f64_from_index(power + 1)? * scale;
                along[power][0] = order * point[power + 1][0];
                along[power][1] = order * point[power + 1][1];
                along[power][2] = order * point[power + 1][2];
            }
        }
        let placed = placement.point(Point3::new(reference[0], reference[1], reference[2]));
        let mut finite = placed.is_finite();
        for lanes in point.iter().chain(&partial).chain(&along) {
            for value in lanes {
                finite &= value.is_finite();
            }
        }
        finite.then_some(Self {
            span,
            usable: true,
            degree: u8::try_from(degree).ok()?,
            low,
            scale,
            reference: [placed.x, placed.y, placed.z],
            point,
            along,
            across: partial,
        })
    }

    /// The placed point, the placed partial along the isoline and the placed
    /// partial across it at `s` in this span. The point is the reference
    /// alone unless `need_point` or `rational`. `None` where a lane is not
    /// finite or the weight vanishes.
    #[inline]
    fn sample(
        &self,
        s: f64,
        rational: bool,
        need_point: bool,
    ) -> Option<(Point3, Vector3, Vector3)> {
        let tau = (s - self.low) * self.scale;
        let horner = |coefficients: &[[f64; 4]; 4], lane: usize| {
            ((coefficients[3][lane] * tau + coefficients[2][lane]) * tau + coefficients[1][lane])
                * tau
                + coefficients[0][lane]
        };
        let slope = |lane: usize| {
            (self.along[2][lane] * tau + self.along[1][lane]) * tau + self.along[0][lane]
        };
        let [x, y, z] = self.reference;
        if !rational {
            let point = if need_point {
                Point3::new(
                    x + horner(&self.point, 0),
                    y + horner(&self.point, 1),
                    z + horner(&self.point, 2),
                )
            } else {
                Point3::new(x, y, z)
            };
            let along = Vector3::new(slope(0), slope(1), slope(2));
            let across = Vector3::new(
                horner(&self.across, 0),
                horner(&self.across, 1),
                horner(&self.across, 2),
            );
            return (point.is_finite() && along.is_finite() && across.is_finite())
                .then_some((point, along, across));
        }
        let weight = horner(&self.point, 3);
        if !(weight.is_finite() && weight != 0.0) {
            return None;
        }
        let inverse = 1.0 / weight;
        let offset = [0, 1, 2].map(|lane| horner(&self.point, lane) * inverse);
        let derivative = |lanes: [f64; 4]| {
            Vector3::new(
                (lanes[0] - offset[0] * lanes[3]) * inverse,
                (lanes[1] - offset[1] * lanes[3]) * inverse,
                (lanes[2] - offset[2] * lanes[3]) * inverse,
            )
        };
        let along = derivative([0, 1, 2, 3].map(slope));
        let across = derivative([0, 1, 2, 3].map(|lane| horner(&self.across, lane)));
        let point = Point3::new(x + offset[0], y + offset[1], z + offset[2]);
        (point.is_finite() && along.is_finite() && across.is_finite())
            .then_some((point, along, across))
    }

    /// Evaluate point, along-isoline partial, and across-isoline partial
    /// across `K` nodes in this span using structure-of-arrays Horner loops
    /// (strict IEEE-754 binary64 arithmetic, no FMA, bit-identical to
    /// [`Self::sample`]).
    #[inline]
    fn sample_batch<const K: usize>(
        &self,
        xs: &[f64; K],
        rational: bool,
        need_point: bool,
    ) -> Option<([Point3; K], [Vector3; K], [Vector3; K])> {
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.low) * self.scale;
        }
        let horner_lane = |coefficients: &[[f64; 4]; 4], lane: usize| -> [f64; K] {
            let c0 = coefficients[0][lane];
            let c1 = coefficients[1][lane];
            let c2 = coefficients[2][lane];
            let c3 = coefficients[3][lane];
            let mut out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = (c2 * t + c1) * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = ((c3 * t + c2) * t + c1) * t + c0;
                }
            }
            out
        };
        let slope_lane = |lane: usize| -> [f64; K] {
            let c0 = self.along[0][lane];
            let c1 = self.along[1][lane];
            let c2 = self.along[2][lane];
            let mut out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = c1 * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = (c2 * t + c1) * t + c0;
                }
            }
            out
        };
        let [rx, ry, rz] = self.reference;
        if !rational {
            let ax = slope_lane(0);
            let ay = slope_lane(1);
            let az = slope_lane(2);
            let cx = horner_lane(&self.across, 0);
            let cy = horner_lane(&self.across, 1);
            let cz = horner_lane(&self.across, 2);
            let mut points = [Point3::new(rx, ry, rz); K];
            if need_point {
                let px = horner_lane(&self.point, 0);
                let py = horner_lane(&self.point, 1);
                let pz = horner_lane(&self.point, 2);
                for i in 0..K {
                    points[i] = Point3::new(rx + px[i], ry + py[i], rz + pz[i]);
                }
            }
            let mut alongs = [Vector3::new(0.0, 0.0, 0.0); K];
            let mut acrosses = [Vector3::new(0.0, 0.0, 0.0); K];
            for i in 0..K {
                let point = points[i];
                let along = Vector3::new(ax[i], ay[i], az[i]);
                let across = Vector3::new(cx[i], cy[i], cz[i]);
                if !(point.is_finite() && along.is_finite() && across.is_finite()) {
                    return None;
                }
                alongs[i] = along;
                acrosses[i] = across;
            }
            return Some((points, alongs, acrosses));
        }
        let pw = horner_lane(&self.point, 3);
        let mut inv_w = [0.0; K];
        for i in 0..K {
            if !(pw[i].is_finite() && pw[i] != 0.0) {
                return None;
            }
            inv_w[i] = 1.0 / pw[i];
        }
        let px = horner_lane(&self.point, 0);
        let py = horner_lane(&self.point, 1);
        let pz = horner_lane(&self.point, 2);
        let ax = slope_lane(0);
        let ay = slope_lane(1);
        let az = slope_lane(2);
        let aw = slope_lane(3);
        let cx = horner_lane(&self.across, 0);
        let cy = horner_lane(&self.across, 1);
        let cz = horner_lane(&self.across, 2);
        let cw = horner_lane(&self.across, 3);
        let mut points = [Point3::new(0.0, 0.0, 0.0); K];
        let mut alongs = [Vector3::new(0.0, 0.0, 0.0); K];
        let mut acrosses = [Vector3::new(0.0, 0.0, 0.0); K];
        for i in 0..K {
            let inverse = inv_w[i];
            let ox = px[i] * inverse;
            let oy = py[i] * inverse;
            let oz = pz[i] * inverse;
            let point = Point3::new(rx + ox, ry + oy, rz + oz);
            let along = Vector3::new(
                (ax[i] - ox * aw[i]) * inverse,
                (ay[i] - oy * aw[i]) * inverse,
                (az[i] - oz * aw[i]) * inverse,
            );
            let across = Vector3::new(
                (cx[i] - ox * cw[i]) * inverse,
                (cy[i] - oy * cw[i]) * inverse,
                (cz[i] - oz * cw[i]) * inverse,
            );
            if !(point.is_finite() && along.is_finite() && across.is_finite()) {
                return None;
            }
            points[i] = point;
            alongs[i] = along;
            acrosses[i] = across;
        }
        Some((points, alongs, acrosses))
    }

    /// Evaluate orientation flux `[d·(du×dv)/3, (du×dv).x, (du×dv).y, (du×dv).z]`
    /// across `K` nodes in this span using `SoA` Horner loops (strict IEEE-754
    /// binary64 arithmetic, no FMA, bit-identical to `sample_batch` followed
    /// by `orientation_density`).
    #[inline]
    fn sample_orientation_flux_batch<const K: usize>(
        &self,
        xs: &[f64; K],
        rational: bool,
        along_u: bool,
        origin: Point3,
    ) -> Option<[[f64; 4]; K]> {
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.low) * self.scale;
        }
        let horner_lane = |coefficients: &[[f64; 4]; 4], lane: usize| -> [f64; K] {
            let c0 = coefficients[0][lane];
            let c1 = coefficients[1][lane];
            let c2 = coefficients[2][lane];
            let c3 = coefficients[3][lane];
            let mut out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = (c2 * t + c1) * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = ((c3 * t + c2) * t + c1) * t + c0;
                }
            }
            out
        };
        let slope_lane = |lane: usize| -> [f64; K] {
            let c0 = self.along[0][lane];
            let c1 = self.along[1][lane];
            let c2 = self.along[2][lane];
            let mut out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = c1 * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    out[i] = (c2 * t + c1) * t + c0;
                }
            }
            out
        };
        let [rx, ry, rz] = self.reference;
        let mut out = [[0.0; 4]; K];
        if !rational {
            let px = horner_lane(&self.point, 0);
            let py = horner_lane(&self.point, 1);
            let pz = horner_lane(&self.point, 2);
            let ax = slope_lane(0);
            let ay = slope_lane(1);
            let az = slope_lane(2);
            let cx = horner_lane(&self.across, 0);
            let cy = horner_lane(&self.across, 1);
            let cz = horner_lane(&self.across, 2);
            for i in 0..K {
                let point = Point3::new(rx + px[i], ry + py[i], rz + pz[i]);
                let along = Vector3::new(ax[i], ay[i], az[i]);
                let across = Vector3::new(cx[i], cy[i], cz[i]);
                if !(point.is_finite() && along.is_finite() && across.is_finite()) {
                    return None;
                }
                let (du, dv) = if along_u {
                    (along, across)
                } else {
                    (across, along)
                };
                let normal = du.cross(dv);
                let d = point.vector_from(origin);
                out[i] = [d.dot(normal) / 3.0, normal.x, normal.y, normal.z];
            }
            return Some(out);
        }
        let pw = horner_lane(&self.point, 3);
        let mut inv_w = [0.0; K];
        for i in 0..K {
            if !(pw[i].is_finite() && pw[i] != 0.0) {
                return None;
            }
            inv_w[i] = 1.0 / pw[i];
        }
        let px = horner_lane(&self.point, 0);
        let py = horner_lane(&self.point, 1);
        let pz = horner_lane(&self.point, 2);
        let ax = slope_lane(0);
        let ay = slope_lane(1);
        let az = slope_lane(2);
        let aw = slope_lane(3);
        let cx = horner_lane(&self.across, 0);
        let cy = horner_lane(&self.across, 1);
        let cz = horner_lane(&self.across, 2);
        let cw = horner_lane(&self.across, 3);
        for i in 0..K {
            let inverse = inv_w[i];
            let ox = px[i] * inverse;
            let oy = py[i] * inverse;
            let oz = pz[i] * inverse;
            let point = Point3::new(rx + ox, ry + oy, rz + oz);
            let along = Vector3::new(
                (ax[i] - ox * aw[i]) * inverse,
                (ay[i] - oy * aw[i]) * inverse,
                (az[i] - oz * aw[i]) * inverse,
            );
            let across = Vector3::new(
                (cx[i] - ox * cw[i]) * inverse,
                (cy[i] - oy * cw[i]) * inverse,
                (cz[i] - oz * cw[i]) * inverse,
            );
            if !(point.is_finite() && along.is_finite() && across.is_finite()) {
                return None;
            }
            let (du, dv) = if along_u {
                (along, across)
            } else {
                (across, along)
            };
            let normal = du.cross(dv);
            let d = point.vector_from(origin);
            out[i] = [d.dot(normal) / 3.0, normal.x, normal.y, normal.z];
        }
        Some(out)
    }

    /// Evaluate `|du × dv|` across `xs` in this span. When `!rational`, skips
    /// evaluating `point` completely. Uses structure-of-arrays Horner loops and
    /// a guarded binary64 cross-product norm (relative error <= 7.9e-13 < 1e-12,
    /// no FMA) with fallback to `du.cross(dv).norm()`.
    #[inline]
    fn sample_normals_norm<const K: usize>(
        &self,
        xs: &[f64; K],
        rational: bool,
        along_u: bool,
    ) -> Option<[f64; K]> {
        let mut out = [0.0; K];
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.low) * self.scale;
        }
        let slope_lane = |lane: usize| -> [f64; K] {
            let c0 = self.along[0][lane];
            let c1 = self.along[1][lane];
            let c2 = self.along[2][lane];
            let mut lane_out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    lane_out[i] = c1 * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    lane_out[i] = (c2 * t + c1) * t + c0;
                }
            }
            lane_out
        };
        let horner_lane = |coefficients: &[[f64; 4]; 4], lane: usize| -> [f64; K] {
            let c0 = coefficients[0][lane];
            let c1 = coefficients[1][lane];
            let c2 = coefficients[2][lane];
            let c3 = coefficients[3][lane];
            let mut lane_out = [0.0; K];
            if self.degree <= 2 {
                for i in 0..K {
                    let t = tau[i];
                    lane_out[i] = (c2 * t + c1) * t + c0;
                }
            } else {
                for i in 0..K {
                    let t = tau[i];
                    lane_out[i] = ((c3 * t + c2) * t + c1) * t + c0;
                }
            }
            lane_out
        };
        if !rational {
            let ax = slope_lane(0);
            let ay = slope_lane(1);
            let az = slope_lane(2);
            let cx = horner_lane(&self.across, 0);
            let cy = horner_lane(&self.across, 1);
            let cz = horner_lane(&self.across, 2);
            for i in 0..K {
                let along = Vector3::new(ax[i], ay[i], az[i]);
                let across = Vector3::new(cx[i], cy[i], cz[i]);
                if !(along.is_finite() && across.is_finite()) {
                    return None;
                }
                let (du, dv) = if along_u {
                    (along, across)
                } else {
                    (across, along)
                };
                let norm = fast_cross_norm(du, dv).unwrap_or_else(|| du.cross(dv).norm());
                if !norm.is_finite() {
                    return None;
                }
                out[i] = norm;
            }
            return Some(out);
        }
        let pw = horner_lane(&self.point, 3);
        let mut inv_w = [0.0; K];
        for i in 0..K {
            if !(pw[i].is_finite() && pw[i] != 0.0) {
                return None;
            }
            inv_w[i] = 1.0 / pw[i];
        }
        let px = horner_lane(&self.point, 0);
        let py = horner_lane(&self.point, 1);
        let pz = horner_lane(&self.point, 2);
        let ax = slope_lane(0);
        let ay = slope_lane(1);
        let az = slope_lane(2);
        let aw = slope_lane(3);
        let cx = horner_lane(&self.across, 0);
        let cy = horner_lane(&self.across, 1);
        let cz = horner_lane(&self.across, 2);
        let cw = horner_lane(&self.across, 3);
        for i in 0..K {
            let inverse = inv_w[i];
            let ox = px[i] * inverse;
            let oy = py[i] * inverse;
            let oz = pz[i] * inverse;
            let along = Vector3::new(
                (ax[i] - ox * aw[i]) * inverse,
                (ay[i] - oy * aw[i]) * inverse,
                (az[i] - oz * aw[i]) * inverse,
            );
            let across = Vector3::new(
                (cx[i] - ox * cw[i]) * inverse,
                (cy[i] - oy * cw[i]) * inverse,
                (cz[i] - oz * cw[i]) * inverse,
            );
            if !(along.is_finite() && across.is_finite()) {
                return None;
            }
            let (du, dv) = if along_u {
                (along, across)
            } else {
                (across, along)
            };
            let norm = fast_cross_norm(du, dv).unwrap_or_else(|| du.cross(dv).norm());
            if !norm.is_finite() {
                return None;
            }
            out[i] = norm;
        }
        Some(out)
    }
}

/// Guarded `|du × dv|` with relative error <= 2*sqrt(3)*2^-42 ≈ 7.9e-13 < 1e-12
/// (pure binary64, no FMA), falling back to `None` when nearly collinear or
/// near range boundaries.
#[inline]
fn fast_cross_norm(du: Vector3, dv: Vector3) -> Option<f64> {
    const LOWER_NORM_SQ: f64 = 1.0e-100;
    const UPPER_NORM_SQ: f64 = 1.0e100;
    let du_sq = du.x * du.x + du.y * du.y + du.z * du.z;
    let dv_sq = dv.x * dv.x + dv.y * dv.y + dv.z * dv.z;
    let nx = du.y * dv.z - du.z * dv.y;
    let ny = du.z * dv.x - du.x * dv.z;
    let nz = du.x * dv.y - du.y * dv.x;
    let n_sq = nx * nx + ny * ny + nz * nz;
    if (LOWER_NORM_SQ..=UPPER_NORM_SQ).contains(&n_sq)
        && (LOWER_NORM_SQ..=UPPER_NORM_SQ).contains(&du_sq)
        && (LOWER_NORM_SQ..=UPPER_NORM_SQ).contains(&dv_sq)
        && n_sq >= (du_sq * dv_sq) * (1.0 / 1_048_576.0)
    {
        let norm = n_sq.sqrt();
        return norm.is_finite().then_some(norm);
    }
    None
}

/// A degree-one NURBS isoline whose weight lane is constant in each of its
/// knot spans, on those spans: the placed point and the placed partial
/// across the isoline are affine in the span's parameter fraction, and the
/// placed partial along it is constant.
pub(crate) struct AffineColumn<'a, 'b> {
    isoline: &'b Isoline<'a>,
}

/// One knot span of an affine isoline.
struct AffineSpan {
    /// The placed point at `low` and its increment over the span.
    point: Point3,
    rise: Vector3,
    /// The placed partial across the isoline at `low` and its increment.
    across: Vector3,
    turn: Vector3,
    /// The placed partial along the isoline, which does not vary.
    along: Vector3,
    /// Whether the isoline runs along `u`.
    along_u: bool,
    normal_scale: f64,
    point_scale: f64,
}

impl AffineColumn<'_, '_> {
    /// Integrate only if contiguous knot spans cover the entire interval.
    /// Fractions refer to the original knot span, even on a trimmed domain.
    /// Keep the integration width in parameter units to avoid subtracting
    /// nearly equal fractions on a short subinterval.
    fn integrate<const K: usize>(
        &self,
        from: f64,
        to: f64,
        mean: impl Fn(&AffineSpan, f64, f64) -> Option<([f64; K], [f64; K])>,
    ) -> Option<([f64; K], [f64; K])> {
        let iso = self.isoline;
        let [lo, hi] = iso.domain;
        if !(lo..=hi).contains(&from) || !(lo..=hi).contains(&to) {
            return None;
        }
        let (mut at, end, sign) = if to < from {
            (to, from, -1.0)
        } else {
            (from, to, 1.0)
        };
        let mut value = [0.0_f64; K];
        let mut error = [0.0; K];
        for i in span(iso.knots, 1, iso.pole_count, at)?..iso.pole_count {
            if at == end {
                break;
            }
            let (low, high) = (*iso.knots.get(i)?, *iso.knots.get(i + 1)?);
            if high <= at {
                continue;
            }
            if low > at {
                return None;
            }
            let left = iso.control_index(i - 1)?;
            let right = iso.control_index(i)?;
            let span = AffineSpan::of(
                iso,
                &[iso.controls[left], iso.controls[right]],
                &[iso.across[left], iso.across[right]],
                [low, high],
            )?;
            let next = high.min(end);
            let (density, scale) = mean(
                &span,
                (at - low) / (high - low),
                (next - low) / (high - low),
            )?;
            for k in 0..K {
                let width = next - at;
                value[k] += sign * width * density[k];
                error[k] += f64::EPSILON
                    * (ANALYTIC_INNER_ROUNDING_UNITS * width * scale[k] + value[k].abs());
                if !value[k].is_finite() || !error[k].is_finite() {
                    return None;
                }
            }
            at = next;
        }
        (at == end).then_some((value, error))
    }

    pub(crate) fn area(&self, from: f64, to: f64) -> Option<(f64, f64)> {
        let ([value], [error]) = self.integrate(from, to, |span, first, last| {
            let (start, increment) = span.normal();
            let a = start + increment.scale(first);
            let b = start + increment.scale(last);
            let mean = mean_length(a, b)?;
            Some(([mean], [span.normal_scale]))
        })?;
        Some((value, error))
    }

    /// The normal is affine. The point moves along the ruling, perpendicular
    /// to every normal, so its displacement contributes zero to the volume
    /// density. The midpoint thus integrates all four components exactly.
    pub(crate) fn orientation(
        &self,
        from: f64,
        to: f64,
        origin: Point3,
    ) -> Option<([f64; 4], [f64; 4])> {
        self.integrate(from, to, |span, first, last| {
            let partials = span.partials(first.midpoint(last));
            let n = partials.du.cross(partials.dv);
            let d = partials.point.vector_from(origin);
            let scale = span.normal_scale;
            let reach = l1(d) + span.point_scale;
            Some((
                [d.dot(n) / 3.0, n.x, n.y, n.z],
                [scale * reach / 3.0, scale, scale, scale],
            ))
        })
    }
}

fn l1(v: Vector3) -> f64 {
    v.x.abs() + v.y.abs() + v.z.abs()
}

impl AffineSpan {
    /// The span's affine pieces, from the two homogeneous controls of the
    /// isoline and their `u` partials. `None` when a weight lane differs
    /// across the span or a value is not finite.
    fn of(
        isoline: &Isoline<'_>,
        controls: &[[f64; 4]; 2],
        across: &[[f64; 4]; 2],
        [low, high]: [f64; 2],
    ) -> Option<Self> {
        let [control, next] = controls;
        let [near, far] = across;
        if control[3].to_bits() != next[3].to_bits() || near[3].to_bits() != far[3].to_bits() {
            return None;
        }
        let weight = control[3];
        let partial_weight = near[3];
        let wide = high - low;
        if !(weight.is_normal() && partial_weight.is_finite() && wide.is_finite() && wide > 0.0) {
            return None;
        }
        let point = Point3::new(
            control[0] / weight,
            control[1] / weight,
            control[2] / weight,
        );
        let rise = Vector3::new(
            (next[0] - control[0]) / weight,
            (next[1] - control[1]) / weight,
            (next[2] - control[2]) / weight,
        );
        let across_at = Vector3::new(
            (near[0] - point.x * partial_weight) / weight,
            (near[1] - point.y * partial_weight) / weight,
            (near[2] - point.z * partial_weight) / weight,
        );
        let turn = Vector3::new(
            (far[0] - near[0] - rise.x * partial_weight) / weight,
            (far[1] - near[1] - rise.y * partial_weight) / weight,
            (far[2] - near[2] - rise.z * partial_weight) / weight,
        );
        let along = Vector3::new(rise.x / wide, rise.y / wide, rise.z / wide);
        let placed = isoline.placement;
        // Bound the products before cancellation in the rational derivative
        // and the cross product. The squared Frobenius norm of the linear
        // placement is 3 scale². The point bound includes translation.
        let local = point.x.abs() + point.y.abs() + point.z.abs() + l1(rise);
        let derivative = l1(across_at) + l1(turn) + local * (partial_weight / weight).abs();
        let normal_scale = 3.0 * placed.scale * placed.scale * l1(along) * derivative;
        let point = placed.point(point);
        let point_scale =
            point.x.abs() + point.y.abs() + point.z.abs() + 3.0 * placed.scale * local;
        let span = Self {
            normal_scale,
            point_scale,
            point,
            rise: placed.vector(rise),
            across: placed.vector(across_at),
            turn: placed.vector(turn),
            along: placed.vector(along),
            along_u: isoline.along_u,
        };
        (span.normal_scale.is_normal()
            && span.point.is_finite()
            && span.rise.is_finite()
            && span.across.is_finite()
            && span.turn.is_finite()
            && span.along.is_finite())
        .then_some(span)
    }

    /// The placed point and partials at a fraction of the span.
    fn partials(&self, fraction: f64) -> Partials {
        let across = self.across + self.turn.scale(fraction);
        let (du, dv) = if self.along_u {
            (self.along, across)
        } else {
            (across, self.along)
        };
        Partials {
            point: self.point.translated(self.rise, fraction),
            du,
            dv,
        }
    }

    /// `S_u × S_v` at fraction `0` and its increment per unit of the
    /// fraction.
    fn normal(&self) -> (Vector3, Vector3) {
        if self.along_u {
            (self.along.cross(self.across), self.along.cross(self.turn))
        } else {
            (self.across.cross(self.along), self.turn.cross(self.along))
        }
    }
}

/// Mean length of the segment from `a` to `b`. Project onto its direction:
/// the primitive of `sqrt(x² + h²)` is `(x r + h² asinh(x/h))/2`, with
/// `r = sqrt(x² + h²)`. Set `s = |a| + |b|`, `d = |b-a|`, `z = d/s` and
/// `k = (|b|-|a|)/d`. The asinh difference is `2 atanh(z)`, the difference
/// of `x r` is `d s (1+k²)/2`, and `4 h² = s² (1-z²)(1-k²)`.
/// This avoids subtracting nearly equal primitives. For small z the error
/// in k is attenuated by `1 - (1-z²) atanh(z)/z = O(z²)`. Near a reversal
/// the derivative of atanh grows without bound. Leave that case to the
/// adaptive rule, which also handles a collapsed ruling or an apex.
fn mean_length(start: Vector3, end: Vector3) -> Option<f64> {
    let (r0, r1) = (start.norm(), end.norm());
    let s = r0 + r1;
    if !s.is_normal() {
        return None;
    }
    let d = (end - start).norm();
    let z = d / s;
    if z == 0.0 {
        return Some(0.5 * s);
    }
    if z >= 1.0 - 1.0 / 256.0 {
        return None;
    }
    let k = ((r1 - r0) / d).clamp(-1.0, 1.0);
    let shape = (1.0 - z) * (1.0 + z) * (z.portable_atanh() / z);
    Some(0.25 * s * (1.0 + k * k + (1.0 - k * k) * shape))
}

/// The knot span of `t` in a clamped knot vector, or `None` outside the
/// domain.
fn span(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<usize> {
    let low = *knots.get(degree)?;
    let high = *knots.get(count)?;
    if !(low..=high).contains(&t) || count <= degree {
        return None;
    }
    if t >= high {
        return (degree..count).rev().find(|&i| knots[i] < knots[i + 1]);
    }
    let found = knots[degree..=count].partition_point(|knot| *knot <= t) + degree;
    found.checked_sub(1)
}

#[inline]
fn span_with_hint(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    hint: &mut Option<usize>,
) -> Option<usize> {
    if let Some(i) = *hint {
        if i >= degree
            && i < count
            && knots
                .get(i)
                .zip(knots.get(i + 1))
                .is_some_and(|(&low, &high)| low <= t && t < high)
        {
            return Some(i);
        }
    }
    let found = span(knots, degree, count, t)?;
    *hint = Some(found);
    Some(found)
}

/// Exact binary64 fast-path constants matching `cadmpeg_ir::eval::fast_nurbs`.
const FAST_BASIS_MIN_BITS: u64 = (1023_u64 - 250) << 52;
const FAST_BASIS_MAX_BITS: u64 = (1023_u64 + 100) << 52;
const FAST_WEIGHT_MIN_BITS: u64 = (1023_u64 - 200) << 52;
const FAST_WEIGHT_MAX_BITS: u64 = (1023_u64 + 200) << 52;
const FAST_COORD_MIN_BITS: u64 = (1023_u64 - 200) << 52;
const FAST_COORD_MAX_BITS: u64 = (1023_u64 + 400) << 52;
const FAST_SETTLED: f64 = f64::from_bits((1023 - 20) << 52);
/// `unit_roundoff / 5e-13` where `unit_roundoff = f64::EPSILON * 0.5 = 2^-53`.
/// Multiplying by the rounding count `(2 * (pu + pv) + 30)` gives a strict
/// `<= 5e-13` relative error bound (2× margin under `1e-12`, zero FMA).
const SECOND_PARTIALS_ACCEPT_UNIT: f64 = (f64::EPSILON * 0.5) / POWER_MAX_REL_ERR;
const MAX_FAST_SECOND_DEGREE: usize = 5;
const FAST_SECOND_SUPPORT: usize = MAX_FAST_SECOND_DEGREE + 1;

const SP_POINT: usize = 0;
const SP_DU: usize = 1;
const SP_DV: usize = 2;
const SP_DUU: usize = 3;
const SP_DUV: usize = 4;
const SP_DVV: usize = 5;
const SP_LEVELS: [[usize; 2]; 6] = [[0, 0], [1, 0], [0, 1], [2, 0], [1, 1], [0, 2]];

#[inline]
fn fast_in_basis_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (FAST_BASIS_MIN_BITS..=FAST_BASIS_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn fast_in_weight_range(value: f64) -> bool {
    (FAST_WEIGHT_MIN_BITS..=FAST_WEIGHT_MAX_BITS).contains(&value.to_bits())
}

#[inline]
fn fast_in_coord_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (FAST_COORD_MIN_BITS..=FAST_COORD_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn fast_normal_product(ratio: f64, factor: f64) -> Option<f64> {
    if factor == 0.0 {
        return Some(0.0);
    }
    let product = ratio * factor;
    product.is_normal().then_some(product)
}

#[inline]
fn fast_cox_step<const J: usize>(
    values: &mut [f64],
    right_d: &[f64],
    left_d: &[f64],
) -> Option<()> {
    let mut saved = 0.0;
    for r in 0..J {
        let value = values[r];
        let right = right_d[r];
        let left = left_d[J - 1 - r];
        let denom = right + left;
        if !denom.is_finite() {
            return None;
        }
        let [right_term, left_term] = if value == 0.0 || denom == 0.0 {
            [0.0; 2]
        } else {
            let ratio = value / denom;
            if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                return None;
            }
            [
                fast_normal_product(ratio, right)?,
                fast_normal_product(ratio, left)?,
            ]
        };
        values[r] = saved + right_term;
        saved = left_term;
    }
    values[J] = saved;
    Some(())
}

#[inline]
fn fast_diff_window<const DEGREE: usize>(window: &[f64], level: &mut [f64]) -> Option<()> {
    let degree_real = f64_from_index(DEGREE)?;
    if !(window[DEGREE] - window[0]).is_finite()
        || !(window[2 * DEGREE + 1] - window[DEGREE + 1]).is_finite()
    {
        return None;
    }
    let mut left = 0.0;
    for local in 0..DEGREE {
        let denom = window[DEGREE + 1 + local] - window[local + 1];
        if !denom.is_finite() {
            return None;
        }
        let right = if denom == 0.0 {
            0.0
        } else {
            degree_real * level[local] / denom
        };
        level[local] = left - right;
        left = right;
    }
    level[DEGREE] = left;
    Some(())
}

#[inline]
const fn exact_basis_work(degree: usize) -> usize {
    let support = degree + 1;
    let storage = if support > 4 { support } else { 0 };
    let recurrence = if degree > 1 {
        degree * (degree + 3) / 2 + 1
    } else {
        0
    };
    storage + recurrence
}

#[inline]
const fn exact_slope_work(degree: usize) -> usize {
    match degree {
        0 => 1,
        d => exact_basis_work(d - 1) + d + 1,
    }
}

#[inline]
const fn exact_value_work(degree: usize, steps: usize) -> usize {
    let support = degree + 1;
    steps + exact_basis_work(degree) + if support > 2 { support } else { 0 }
}

#[inline]
const fn exact_curvature_work(degree: usize) -> usize {
    match degree {
        0 | 1 => 0,
        d => exact_slope_work(d - 1) + d + 1,
    }
}

#[derive(Clone, Copy)]
struct FastSecondBasis {
    span: usize,
    degree: usize,
    steps: usize,
    levels: [[f64; FAST_SECOND_SUPPORT]; 3],
}

impl FastSecondBasis {
    fn fill(
        knots: &[f64],
        degree: usize,
        count: usize,
        t: f64,
        hint: &mut Option<usize>,
    ) -> Option<Self> {
        if degree > MAX_FAST_SECOND_DEGREE {
            return None;
        }
        let (span, steps) = match *hint {
            Some(s)
                if s >= degree
                    && s < count
                    && knots[s] <= t
                    && (t < knots[s + 1] || (s + 1 == count && t == knots[s + 1])) =>
            {
                let steps = if t == knots[degree] || t == knots[count] {
                    0
                } else {
                    span_interior_steps(degree, count, s)
                };
                (s, steps)
            }
            _ => {
                let (s, steps) = find_nurbs_span_counting(knots, degree, count, t)?;
                *hint = Some(s);
                (s, steps)
            }
        };
        let window = knots.get(span.checked_sub(degree)?..=span.checked_add(degree + 1)?)?;
        let mut levels = [[0.0_f64; FAST_SECOND_SUPPORT]; 3];
        let [values, slopes, curvatures] = &mut levels;
        match degree {
            0 => {
                values[0] = 1.0;
                return Some(Self {
                    span,
                    degree,
                    steps,
                    levels,
                });
            }
            1 => {
                let right0 = window[2] - t;
                let left0 = t - window[1];
                let denom = right0 + left0;
                if !right0.is_finite() || !left0.is_finite() || !denom.is_finite() {
                    return None;
                }
                slopes[0] = 1.0;
                let [right_term, left_term] = if denom == 0.0 {
                    [0.0; 2]
                } else {
                    let ratio = 1.0 / denom;
                    if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                        return None;
                    }
                    [
                        fast_normal_product(ratio, right0)?,
                        fast_normal_product(ratio, left0)?,
                    ]
                };
                values[0] = right_term;
                values[1] = left_term;
                fast_diff_window::<1>(window, slopes)?;
            }
            2 => {
                let right_d = [window[3] - t, window[4] - t];
                let left_d = [t - window[2], t - window[1]];
                if !right_d[0].is_finite()
                    || !right_d[1].is_finite()
                    || !left_d[0].is_finite()
                    || !left_d[1].is_finite()
                {
                    return None;
                }
                values[0] = 1.0;
                curvatures[0] = 1.0;
                fast_cox_step::<1>(values, &right_d, &left_d)?;
                slopes[0] = values[0];
                slopes[1] = values[1];
                fast_cox_step::<2>(values, &right_d, &left_d)?;
                fast_diff_window::<2>(window, slopes)?;
                fast_diff_window::<1>(&window[1..], curvatures)?;
                fast_diff_window::<2>(window, curvatures)?;
            }
            3 => {
                let right_d = [window[4] - t, window[5] - t, window[6] - t];
                let left_d = [t - window[3], t - window[2], t - window[1]];
                if !right_d.iter().chain(&left_d).all(|x| x.is_finite()) {
                    return None;
                }
                values[0] = 1.0;
                fast_cox_step::<1>(values, &right_d, &left_d)?;
                curvatures[0] = values[0];
                curvatures[1] = values[1];
                fast_cox_step::<2>(values, &right_d, &left_d)?;
                slopes[0] = values[0];
                slopes[1] = values[1];
                slopes[2] = values[2];
                fast_cox_step::<3>(values, &right_d, &left_d)?;
                fast_diff_window::<3>(window, slopes)?;
                fast_diff_window::<2>(&window[1..], curvatures)?;
                fast_diff_window::<3>(window, curvatures)?;
            }
            4 => {
                let right_d = [window[5] - t, window[6] - t, window[7] - t, window[8] - t];
                let left_d = [t - window[4], t - window[3], t - window[2], t - window[1]];
                if !right_d.iter().chain(&left_d).all(|x| x.is_finite()) {
                    return None;
                }
                values[0] = 1.0;
                fast_cox_step::<1>(values, &right_d, &left_d)?;
                fast_cox_step::<2>(values, &right_d, &left_d)?;
                curvatures[..3].copy_from_slice(&values[..3]);
                fast_cox_step::<3>(values, &right_d, &left_d)?;
                slopes[..4].copy_from_slice(&values[..4]);
                fast_cox_step::<4>(values, &right_d, &left_d)?;
                fast_diff_window::<4>(window, slopes)?;
                fast_diff_window::<3>(&window[1..], curvatures)?;
                fast_diff_window::<4>(window, curvatures)?;
            }
            5 => {
                let right_d = [
                    window[6] - t,
                    window[7] - t,
                    window[8] - t,
                    window[9] - t,
                    window[10] - t,
                ];
                let left_d = [
                    t - window[5],
                    t - window[4],
                    t - window[3],
                    t - window[2],
                    t - window[1],
                ];
                if !right_d.iter().chain(&left_d).all(|x| x.is_finite()) {
                    return None;
                }
                values[0] = 1.0;
                fast_cox_step::<1>(values, &right_d, &left_d)?;
                fast_cox_step::<2>(values, &right_d, &left_d)?;
                fast_cox_step::<3>(values, &right_d, &left_d)?;
                curvatures[..4].copy_from_slice(&values[..4]);
                fast_cox_step::<4>(values, &right_d, &left_d)?;
                slopes[..5].copy_from_slice(&values[..5]);
                fast_cox_step::<5>(values, &right_d, &left_d)?;
                fast_diff_window::<5>(window, slopes)?;
                fast_diff_window::<4>(&window[1..], curvatures)?;
                fast_diff_window::<5>(window, curvatures)?;
            }
            _ => return None,
        }
        for level in &levels {
            for &value in &level[..=degree] {
                if !fast_in_basis_range_or_zero(value) {
                    return None;
                }
            }
        }
        Some(Self {
            span,
            degree,
            steps,
            levels,
        })
    }

    #[inline]
    fn first(&self) -> usize {
        self.span - self.degree
    }

    #[inline]
    fn largest(&self) -> usize {
        let values = &self.levels[0][..=self.degree];
        (1..values.len()).fold(0, |best, i| {
            if values[i].abs() > values[best].abs() {
                i
            } else {
                best
            }
        })
    }
}

#[derive(Clone, Copy, Default)]
struct Lanes4 {
    sum: [f64; 4],
    magnitude: [f64; 4],
}

impl Lanes4 {
    #[inline]
    fn add<const RATIONAL: bool>(&mut self, blend: f64, lanes: &Self) {
        let mag = blend.abs();
        let limit = if RATIONAL { 4 } else { 3 };
        for lane in 0..limit {
            self.sum[lane] += blend * lanes.sum[lane];
            self.magnitude[lane] += mag * lanes.magnitude[lane];
        }
    }

    #[inline]
    fn untranslated(&self, reference: [f64; 3]) -> Self {
        let mut out = *self;
        for (axis, r) in reference.into_iter().enumerate() {
            out.sum[axis] += r * self.sum[3];
            out.magnitude[axis] += r.abs() * self.magnitude[3];
        }
        out
    }
}

#[inline]
fn lanes_accepted(vectors: &[[f64; 3]], scales: &[[f64; 3]], acceptance: f64) -> bool {
    let largest = vectors
        .iter()
        .flatten()
        .fold(0.0_f64, |acc, v| acc.max(v.abs()));
    let scale = scales.iter().flatten().fold(0.0_f64, |acc, v| acc.max(*v));
    largest.is_finite() && scale.is_finite() && largest >= acceptance * scale
}

fn replays_grid_poly(u_values: &[f64], v_values: &[f64]) -> usize {
    let mut sum = 0.0_f64;
    let mut largest = 0.0_f64;
    for &u_val in u_values {
        if u_val == 0.0 {
            continue;
        }
        for &v_val in v_values {
            if v_val == 0.0 {
                continue;
            }
            let term = u_val * v_val;
            sum += term;
            largest = largest.max(term.abs());
        }
    }
    usize::from(largest != 0.0 && sum.abs() / largest < f64::EPSILON)
}

fn replays_grid_surface(
    pole_grid: &NurbsPoleGrid<FinitePoint3>,
    first_pole: [usize; 2],
    u_values: &[f64],
    v_values: &[f64],
    untranslated: &Lanes4,
) -> usize {
    let open = [0, 1, 2, 3].map(|lane| {
        let (sum, magnitude) = (untranslated.sum[lane], untranslated.magnitude[lane]);
        magnitude != 0.0 && sum.abs() < FAST_SETTLED * magnitude
    });
    if !open[0] && !open[1] && !open[2] && !open[3] {
        return 0;
    }
    if open == [false, false, false, true] {
        return match pole_grid {
            NurbsPoleGrid::Polynomial { .. } => replays_grid_poly(u_values, v_values),
            NurbsPoleGrid::Rational { rows } => {
                let mut sum = 0.0_f64;
                let mut largest = 0.0_f64;
                for (row, &u_val) in rows[first_pole[0]..].iter().zip(u_values) {
                    if u_val == 0.0 {
                        continue;
                    }
                    for (pole, &v_val) in row[first_pole[1]..].iter().zip(v_values) {
                        if v_val == 0.0 {
                            continue;
                        }
                        let term = u_val * v_val * pole.weight.get();
                        sum += term;
                        largest = largest.max(term.abs());
                    }
                }
                usize::from(largest != 0.0 && sum.abs() / largest < f64::EPSILON)
            }
        };
    }
    let mut sums = [0.0_f64; 4];
    let mut largest = [0.0_f64; 4];
    match pole_grid {
        NurbsPoleGrid::Polynomial { rows } => {
            for (row, &u_val) in rows[first_pole[0]..].iter().zip(u_values) {
                if u_val == 0.0 {
                    continue;
                }
                for (pole, &v_val) in row[first_pole[1]..].iter().zip(v_values) {
                    if v_val == 0.0 {
                        continue;
                    }
                    let p = pole.get();
                    let blend = u_val * v_val;
                    for (lane, factor) in [p.x, p.y, p.z, 1.0].into_iter().enumerate() {
                        if open[lane] {
                            let term = blend * factor;
                            sums[lane] += term;
                            largest[lane] = largest[lane].max(term.abs());
                        }
                    }
                }
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for (row, &u_val) in rows[first_pole[0]..].iter().zip(u_values) {
                if u_val == 0.0 {
                    continue;
                }
                for (pole, &v_val) in row[first_pole[1]..].iter().zip(v_values) {
                    if v_val == 0.0 {
                        continue;
                    }
                    let p = pole.point.get();
                    let blend = u_val * v_val * pole.weight.get();
                    for (lane, factor) in [p.x, p.y, p.z, 1.0].into_iter().enumerate() {
                        if open[lane] {
                            let term = blend * factor;
                            sums[lane] += term;
                            largest[lane] = largest[lane].max(term.abs());
                        }
                    }
                }
            }
        }
    }
    (0..4)
        .filter(|&lane| {
            open[lane] && largest[lane] != 0.0 && sums[lane].abs() / largest[lane] < f64::EPSILON
        })
        .count()
}

/// Fast binary64 NURBS surface point, first, and second partials for degree
/// `<= 5` with exact `WorkBudget` parity matching
/// `cadmpeg_ir::eval::nurbs_surface_second_partials` (zero FMA, `<= 5e-13`
/// relative rounding bound). Returns `Ok(None)` uncharged on any guard miss
/// or when remaining budget is smaller than the exact charge.
pub(crate) fn nurbs_surface_second_partials_fast_in_domain_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<SecondPartials>> {
    if !u.is_finite() || !v.is_finite() {
        return Ok(None);
    }
    let (Ok(u_deg), Ok(v_deg)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    if u_deg > MAX_FAST_SECOND_DEGREE || v_deg > MAX_FAST_SECOND_DEGREE {
        return Ok(None);
    }
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let (u_count, v_count) = (surface.u_count(), surface.v_count());
    if u_count <= u_deg || v_count <= v_deg || u_knots.len() <= u_count || v_knots.len() <= v_count
    {
        return Ok(None);
    }
    let (u0, u1) = (u_knots[u_deg], u_knots[u_count]);
    let (v0, v1) = (v_knots[v_deg], v_knots[v_count]);
    if !(u0..=u1).contains(&u) || !(v0..=v1).contains(&v) {
        return Ok(None);
    }
    let (mut u_hint, mut v_hint) = match *span_hint {
        Some((uh, vh)) => (Some(uh), Some(vh)),
        None => (None, None),
    };
    let (Some(u_basis), Some(v_basis)) = (
        FastSecondBasis::fill(u_knots, u_deg, u_count, u, &mut u_hint),
        FastSecondBasis::fill(v_knots, v_deg, v_count, v, &mut v_hint),
    ) else {
        return Ok(None);
    };
    *span_hint = Some((u_basis.span, v_basis.span));
    let u_first = u_basis.first();
    let v_first = v_basis.first();
    let u_rows = u_first..u_first + u_deg + 1;
    let v_cols = v_first..v_first + v_deg + 1;
    let mut sums = [Lanes4::default(); 6];
    let mut admitted = true;
    let reference: [f64; 3];
    let rational: bool;
    match surface.pole_grid() {
        NurbsPoleGrid::Rational { rows } => {
            rational = true;
            let Some(active_rows) = rows.get(u_rows) else {
                return Ok(None);
            };
            let Some(ref_pole) = active_rows
                .get(u_basis.largest())
                .and_then(|r| r.get(v_first + v_basis.largest()))
            else {
                return Ok(None);
            };
            let rp = ref_pole.point.get();
            reference = [rp.x, rp.y, rp.z];
            for (a, row) in active_rows.iter().enumerate() {
                let Some(active_cols) = row.get(v_cols.clone()) else {
                    return Ok(None);
                };
                let mut along = [Lanes4::default(); 3];
                for (b, pole) in active_cols.iter().enumerate() {
                    let p = pole.point.get();
                    let w = pole.weight.get();
                    admitted &= fast_in_weight_range(w)
                        & fast_in_coord_range_or_zero(p.x)
                        & fast_in_coord_range_or_zero(p.y)
                        & fast_in_coord_range_or_zero(p.z);
                    let sx = (p.x - reference[0]) * w;
                    let sy = (p.y - reference[1]) * w;
                    let sz = (p.z - reference[2]) * w;
                    let mx = sx.abs();
                    let my = sy.abs();
                    let mz = sz.abs();
                    for (level, al) in along.iter_mut().enumerate() {
                        let blend = v_basis.levels[level][b];
                        let mag = blend.abs();
                        al.sum[0] += blend * sx;
                        al.sum[1] += blend * sy;
                        al.sum[2] += blend * sz;
                        al.sum[3] += blend * w;
                        al.magnitude[0] += mag * mx;
                        al.magnitude[1] += mag * my;
                        al.magnitude[2] += mag * mz;
                        al.magnitude[3] += mag * w;
                    }
                }
                for (sum, [ul, vl]) in sums.iter_mut().zip(SP_LEVELS) {
                    sum.add::<true>(u_basis.levels[ul][a], &along[vl]);
                }
            }
        }
        NurbsPoleGrid::Polynomial { rows } => {
            rational = false;
            let Some(active_rows) = rows.get(u_rows) else {
                return Ok(None);
            };
            let Some(ref_pole) = active_rows
                .get(u_basis.largest())
                .and_then(|r| r.get(v_first + v_basis.largest()))
            else {
                return Ok(None);
            };
            let rp = ref_pole.get();
            reference = [rp.x, rp.y, rp.z];
            let mut unit_sum = [0.0_f64; 3];
            let mut unit_mag = [0.0_f64; 3];
            for level in 0..3 {
                let mut s = 0.0_f64;
                let mut m = 0.0_f64;
                for &val in &v_basis.levels[level][..=v_deg] {
                    s += val;
                    m += val.abs();
                }
                unit_sum[level] = s;
                unit_mag[level] = m;
            }
            for (a, row) in active_rows.iter().enumerate() {
                let Some(active_cols) = row.get(v_cols.clone()) else {
                    return Ok(None);
                };
                let mut along_sum = [[0.0_f64; 3]; 3];
                let mut along_mag = [[0.0_f64; 3]; 3];
                for (b, pole) in active_cols.iter().enumerate() {
                    let p = pole.get();
                    admitted &= fast_in_coord_range_or_zero(p.x)
                        & fast_in_coord_range_or_zero(p.y)
                        & fast_in_coord_range_or_zero(p.z);
                    let dx = p.x - reference[0];
                    let dy = p.y - reference[1];
                    let dz = p.z - reference[2];
                    let adx = dx.abs();
                    let ady = dy.abs();
                    let adz = dz.abs();
                    for level in 0..3 {
                        let blend = v_basis.levels[level][b];
                        let mag = blend.abs();
                        along_sum[level][0] += blend * dx;
                        along_sum[level][1] += blend * dy;
                        along_sum[level][2] += blend * dz;
                        along_mag[level][0] += mag * adx;
                        along_mag[level][1] += mag * ady;
                        along_mag[level][2] += mag * adz;
                    }
                }
                for (sum, [ul, vl]) in sums.iter_mut().zip(SP_LEVELS) {
                    let blend = u_basis.levels[ul][a];
                    let mag = blend.abs();
                    for axis in 0..3 {
                        sum.sum[axis] += blend * along_sum[vl][axis];
                        sum.magnitude[axis] += mag * along_mag[vl][axis];
                    }
                    sum.sum[3] += blend * unit_sum[vl];
                    sum.magnitude[3] += mag * unit_mag[vl];
                }
            }
        }
    }
    if !admitted || !sums[SP_POINT].sum[3].is_normal() {
        return Ok(None);
    }
    let weight = sums[SP_POINT].sum[3];
    let weights = sums.map(|l| l.sum[3]);
    let w_scales = sums.map(|l| l.magnitude[3]);
    let unit = !rational && weight == 1.0 && weights[1..].iter().all(|&w| w == 0.0);
    let mut values = [[0.0_f64; 3]; 6];
    let mut scales = [[0.0_f64; 3]; 6];
    let mut quotient = |idx: usize, axis: usize, num: f64, scale: f64| {
        let val = if unit { num } else { num / weight };
        values[idx][axis] = val;
        let bound = scale + val.abs() * w_scales[SP_POINT];
        scales[idx][axis] = if unit { bound } else { bound / weight.abs() };
        (val, scales[idx][axis])
    };
    for axis in 0..3 {
        let ls = sums.map(|l| l.sum[axis]);
        let ms = sums.map(|l| l.magnitude[axis]);
        let pt = quotient(SP_POINT, axis, ls[SP_POINT], ms[SP_POINT]);
        let du = quotient(
            SP_DU,
            axis,
            ls[SP_DU] - weights[SP_DU] * pt.0,
            ms[SP_DU] + w_scales[SP_DU] * pt.0.abs() + weights[SP_DU].abs() * pt.1,
        );
        let dv = quotient(
            SP_DV,
            axis,
            ls[SP_DV] - weights[SP_DV] * pt.0,
            ms[SP_DV] + w_scales[SP_DV] * pt.0.abs() + weights[SP_DV].abs() * pt.1,
        );
        for (idx, lw, lval, rw, rval) in [
            (SP_DUU, SP_DU, du, SP_DU, du),
            (SP_DUV, SP_DU, dv, SP_DV, du),
            (SP_DVV, SP_DV, dv, SP_DV, dv),
        ] {
            quotient(
                idx,
                axis,
                ls[idx] - weights[idx] * pt.0 - weights[lw] * lval.0 - weights[rw] * rval.0,
                ms[idx]
                    + w_scales[idx] * pt.0.abs()
                    + weights[idx].abs() * pt.1
                    + w_scales[lw] * lval.0.abs()
                    + weights[lw].abs() * lval.1
                    + w_scales[rw] * rval.0.abs()
                    + weights[rw].abs() * rval.1,
            );
        }
    }
    if !rational {
        let zero_u = u_deg == 0 || (u_deg == 1 && u_basis.levels[1][0] == -u_basis.levels[1][1]);
        if zero_u {
            values[SP_DUU] = [0.0; 3];
            scales[SP_DUU] = [0.0; 3];
        }
        let zero_v = v_deg == 0 || (v_deg == 1 && v_basis.levels[1][0] == -v_basis.levels[1][1]);
        if zero_v {
            values[SP_DVV] = [0.0; 3];
            scales[SP_DVV] = [0.0; 3];
        }
    }
    let acceptance =
        f64_from_index(2 * (u_deg + v_deg) + 30).unwrap_or(64.0) * SECOND_PARTIALS_ACCEPT_UNIT;
    let abs_point = [0, 1, 2].map(|axis| reference[axis] + values[SP_POINT][axis]);
    if !abs_point.iter().all(|x| x.is_finite())
        || !lanes_accepted(&[abs_point], &[scales[SP_POINT]], acceptance)
        || !lanes_accepted(&[values[SP_DU]], &[scales[SP_DU]], acceptance)
        || !lanes_accepted(&[values[SP_DV]], &[scales[SP_DV]], acceptance)
        || !lanes_accepted(
            &[values[SP_DUU], values[SP_DUV], values[SP_DVV]],
            &[scales[SP_DUU], scales[SP_DUV], scales[SP_DVV]],
            acceptance,
        )
    {
        return Ok(None);
    }
    if !values[1..].iter().flatten().all(|x| x.is_finite()) {
        return Ok(None);
    }
    let terms = (u_deg + 1) * (v_deg + 1);
    let first_pole = [u_first, v_first];
    let pole_grid = surface.pole_grid();
    let sum_work = |idx: usize| -> usize {
        let [ul, vl] = SP_LEVELS[idx];
        let u_slice = &u_basis.levels[ul][..=u_deg];
        let v_slice = &v_basis.levels[vl][..=v_deg];
        let replay = replays_grid_surface(
            pole_grid,
            first_pole,
            u_slice,
            v_slice,
            &sums[idx].untranslated(reference),
        );
        terms * (5 + replay)
    };
    let point_work = exact_value_work(u_deg, u_basis.steps)
        + exact_value_work(v_deg, v_basis.steps)
        + sum_work(SP_POINT);
    let first_work =
        exact_slope_work(u_deg) + exact_slope_work(v_deg) + sum_work(SP_DU) + sum_work(SP_DV);
    let second_work = exact_curvature_work(u_deg)
        + exact_curvature_work(v_deg)
        + sum_work(SP_DUU)
        + sum_work(SP_DUV)
        + sum_work(SP_DVV);
    let total_work = point_work + first_work + second_work;
    if eval.work.remaining() < total_work {
        return Ok(None);
    }
    eval.charge(total_work)?;
    Ok(Some(SecondPartials {
        first: Partials {
            point: placement.point(Point3::new(abs_point[0], abs_point[1], abs_point[2])),
            du: placement.vector(Vector3::new(
                values[SP_DU][0],
                values[SP_DU][1],
                values[SP_DU][2],
            )),
            dv: placement.vector(Vector3::new(
                values[SP_DV][0],
                values[SP_DV][1],
                values[SP_DV][2],
            )),
        },
        second: [SP_DUU, SP_DUV, SP_DVV].map(|idx| {
            placement.vector(Vector3::new(values[idx][0], values[idx][1], values[idx][2]))
        }),
    }))
}

/// Fast binary64 point and first partials for a plain NURBS surface of degree
/// at most [`MAX_COLUMN_DEGREE`], returning `None` to fall back to the exact
/// IR evaluator on range loss, non-normal weights, or higher degrees.
#[cfg(test)]
pub(crate) fn nurbs_surface_partials_fast(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
) -> Measure<Option<Partials>> {
    nurbs_surface_partials_fast_with_hint(eval, surface, u, v, domain, placement, &mut None)
}

/// [`nurbs_surface_partials_fast`] using a mutable `(u_span, v_span)` hint
/// for sequential Newton steps.
#[cfg(test)]
pub(crate) fn nurbs_surface_partials_fast_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Partials>> {
    let [[u0, u1], [v0, v1]] = domain;
    let u = if surface.u_periodic() && !(u0..=u1).contains(&u) {
        u0 + (u - u0).rem_euclid(u1 - u0)
    } else {
        u
    };
    let v = if surface.v_periodic() && !(v0..=v1).contains(&v) {
        v0 + (v - v0).rem_euclid(v1 - v0)
    } else {
        v
    };
    nurbs_surface_partials_fast_in_domain_with_hint(
        eval, surface, u, v, domain, placement, span_hint,
    )
}

/// [`nurbs_surface_partials_fast_with_hint`] after periodic parameters are already wrapped into `domain`.
pub(crate) fn nurbs_surface_partials_fast_in_domain_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Partials>> {
    nurbs_surface_partials_fast_in_domain_with_hint_inner(
        eval,
        surface,
        [u, v],
        domain,
        placement,
        span_hint,
        true,
    )
}

/// [`nurbs_surface_partials_fast_in_domain_with_hint`] without charging `eval`,
/// used after point-only pre-check already charged full partials work for the same sample.
pub(crate) fn nurbs_surface_partials_fast_in_domain_uncharged_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Partials>> {
    nurbs_surface_partials_fast_in_domain_with_hint_inner(
        eval,
        surface,
        [u, v],
        domain,
        placement,
        span_hint,
        false,
    )
}

fn nurbs_surface_partials_fast_in_domain_with_hint_inner(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    [u, v]: [f64; 2],
    [[u0, u1], [v0, v1]]: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
    charge: bool,
) -> Measure<Option<Partials>> {
    let (Some(u), Some(v)) = (in_domain(u, [u0, u1]), in_domain(v, [v0, v1])) else {
        return Ok(None);
    };
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    if u_degree > MAX_COLUMN_DEGREE || v_degree > MAX_COLUMN_DEGREE {
        return Ok(None);
    }
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let (u_count, v_count) = (surface.u_count(), surface.v_count());
    let (mut u_hint, mut v_hint) = match *span_hint {
        Some((uh, vh)) => (Some(uh), Some(vh)),
        None => (None, None),
    };
    let (Some(u_span), Some(v_span)) = (
        span_with_hint(u_knots, u_degree, u_count, u, &mut u_hint),
        span_with_hint(v_knots, v_degree, v_count, v, &mut v_hint),
    ) else {
        return Ok(None);
    };
    *span_hint = Some((u_span, v_span));
    let at = SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_degree,
        v_degree,
        u_span,
        v_span,
        u,
        v,
        placement,
    };
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
    match (u_degree, v_degree, rational) {
        (3, 3, false) => {
            contract_surface_partials_fixed::<3, 3, 4, 4, false>(eval, surface, &at, charge)
        }
        (3, 3, true) => {
            contract_surface_partials_fixed::<3, 3, 4, 4, true>(eval, surface, &at, charge)
        }
        (3, 2, false) => {
            contract_surface_partials_fixed::<3, 2, 4, 3, false>(eval, surface, &at, charge)
        }
        (3, 2, true) => {
            contract_surface_partials_fixed::<3, 2, 4, 3, true>(eval, surface, &at, charge)
        }
        (2, 3, false) => {
            contract_surface_partials_fixed::<2, 3, 3, 4, false>(eval, surface, &at, charge)
        }
        (2, 3, true) => {
            contract_surface_partials_fixed::<2, 3, 3, 4, true>(eval, surface, &at, charge)
        }
        (2, 2, false) => {
            contract_surface_partials_fixed::<2, 2, 3, 3, false>(eval, surface, &at, charge)
        }
        (2, 2, true) => {
            contract_surface_partials_fixed::<2, 2, 3, 3, true>(eval, surface, &at, charge)
        }
        (1, 3, false) => {
            contract_surface_partials_fixed::<1, 3, 2, 4, false>(eval, surface, &at, charge)
        }
        (1, 3, true) => {
            contract_surface_partials_fixed::<1, 3, 2, 4, true>(eval, surface, &at, charge)
        }
        (3, 1, false) => {
            contract_surface_partials_fixed::<3, 1, 4, 2, false>(eval, surface, &at, charge)
        }
        (3, 1, true) => {
            contract_surface_partials_fixed::<3, 1, 4, 2, true>(eval, surface, &at, charge)
        }
        (1, 2, false) => {
            contract_surface_partials_fixed::<1, 2, 2, 3, false>(eval, surface, &at, charge)
        }
        (1, 2, true) => {
            contract_surface_partials_fixed::<1, 2, 2, 3, true>(eval, surface, &at, charge)
        }
        (2, 1, false) => {
            contract_surface_partials_fixed::<2, 1, 3, 2, false>(eval, surface, &at, charge)
        }
        (2, 1, true) => {
            contract_surface_partials_fixed::<2, 1, 3, 2, true>(eval, surface, &at, charge)
        }
        (1, 1, false) => {
            contract_surface_partials_fixed::<1, 1, 2, 2, false>(eval, surface, &at, charge)
        }
        (1, 1, true) => {
            contract_surface_partials_fixed::<1, 1, 2, 2, true>(eval, surface, &at, charge)
        }
        _ if u_degree <= 3 && v_degree <= 3 => {
            contract_surface_partials::<4>(eval, surface, &at, charge)
        }
        _ => contract_surface_partials::<{ MAX_COLUMN_DEGREE + 1 }>(eval, surface, &at, charge),
    }
}

struct SurfaceEvalPoint<'a> {
    u_knots: &'a [f64],
    v_knots: &'a [f64],
    u_degree: usize,
    v_degree: usize,
    u_span: usize,
    v_span: usize,
    u: f64,
    v: f64,
    placement: Placement,
}

fn finish_partials<const RATIONAL: bool>(
    point: [f64; 4],
    du_lanes: [f64; 4],
    dv_lanes: [f64; 4],
    placement: Placement,
) -> Option<Partials> {
    let (at, du, dv) = if RATIONAL {
        let weight = point[3];
        if !weight.is_normal() {
            return None;
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return None;
        }
        let at = Point3::new(point[0] * inv_w, point[1] * inv_w, point[2] * inv_w);
        let du = Vector3::new(
            (du_lanes[0] - at.x * du_lanes[3]) * inv_w,
            (du_lanes[1] - at.y * du_lanes[3]) * inv_w,
            (du_lanes[2] - at.z * du_lanes[3]) * inv_w,
        );
        let dv = Vector3::new(
            (dv_lanes[0] - at.x * dv_lanes[3]) * inv_w,
            (dv_lanes[1] - at.y * dv_lanes[3]) * inv_w,
            (dv_lanes[2] - at.z * dv_lanes[3]) * inv_w,
        );
        (at, du, dv)
    } else {
        (
            Point3::new(point[0], point[1], point[2]),
            Vector3::new(du_lanes[0], du_lanes[1], du_lanes[2]),
            Vector3::new(dv_lanes[0], dv_lanes[1], dv_lanes[2]),
        )
    };
    let finite = |v: Vector3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
    if !(at.x.is_finite() && at.y.is_finite() && at.z.is_finite() && finite(du) && finite(dv)) {
        return None;
    }
    Some(Partials {
        point: placement.point(at),
        du: placement.vector(du),
        dv: placement.vector(dv),
    })
}

fn contract_surface_partials_fixed<
    const PU: usize,
    const PV: usize,
    const NU: usize,
    const NV: usize,
    const RATIONAL: bool,
>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
    charge: bool,
) -> Measure<Option<Partials>> {
    const {
        assert!(NU == PU + 1);
        assert!(NV == PV + 1);
    }
    let &SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_span,
        v_span,
        u,
        v,
        placement,
        ..
    } = at_point;
    let mut u_vals = [0.0; NU];
    let mut u_slopes = [0.0; NU];
    let mut v_vals = [0.0; NV];
    let mut v_slopes = [0.0; NV];
    if !eval_basis_fixed::<NU, PU>(u_knots, u_span, u, &mut u_vals, &mut u_slopes)
        || !eval_basis_fixed::<NV, PV>(v_knots, v_span, v, &mut v_vals, &mut v_slopes)
    {
        return Ok(None);
    }
    if charge {
        let work = NU * NV + NU * (NU + 1) + NV * (NV + 1);
        eval.charge(work)?;
    }
    let u_start = u_span - PU;
    let v_start = v_span - PV;
    let mut point = [0.0; 4];
    let mut du_lanes = [0.0; 4];
    let mut dv_lanes = [0.0; 4];
    match (RATIONAL, surface.pole_grid()) {
        (false, NurbsPoleGrid::Polynomial { rows }) => {
            let active_rows = &rows[u_start..=u_span];
            for a in 0..NU {
                let active_cols = &active_rows[a][v_start..=v_span];
                let mut row_val = [0.0; 3];
                let mut row_dv = [0.0; 3];
                for b in 0..NV {
                    let p = active_cols[b].get();
                    let vb = v_vals[b];
                    let sb = v_slopes[b];
                    row_val[0] += vb * p.x;
                    row_val[1] += vb * p.y;
                    row_val[2] += vb * p.z;
                    row_dv[0] += sb * p.x;
                    row_dv[1] += sb * p.y;
                    row_dv[2] += sb * p.z;
                }
                let ua = u_vals[a];
                let sa = u_slopes[a];
                point[0] += ua * row_val[0];
                point[1] += ua * row_val[1];
                point[2] += ua * row_val[2];
                du_lanes[0] += sa * row_val[0];
                du_lanes[1] += sa * row_val[1];
                du_lanes[2] += sa * row_val[2];
                dv_lanes[0] += ua * row_dv[0];
                dv_lanes[1] += ua * row_dv[1];
                dv_lanes[2] += ua * row_dv[2];
            }
        }
        (true, NurbsPoleGrid::Rational { rows }) => {
            let active_rows = &rows[u_start..=u_span];
            for a in 0..NU {
                let active_cols = &active_rows[a][v_start..=v_span];
                let mut row_val = [0.0; 4];
                let mut row_dv = [0.0; 4];
                for b in 0..NV {
                    let pole = &active_cols[b];
                    let p = pole.point.get();
                    let w = pole.weight.get();
                    if !w.is_normal() {
                        return Ok(None);
                    }
                    let vb = v_vals[b];
                    let sb = v_slopes[b];
                    let hx = p.x * w;
                    let hy = p.y * w;
                    let hz = p.z * w;
                    row_val[0] += vb * hx;
                    row_val[1] += vb * hy;
                    row_val[2] += vb * hz;
                    row_val[3] += vb * w;
                    row_dv[0] += sb * hx;
                    row_dv[1] += sb * hy;
                    row_dv[2] += sb * hz;
                    row_dv[3] += sb * w;
                }
                let ua = u_vals[a];
                let sa = u_slopes[a];
                for lane in 0..4 {
                    point[lane] += ua * row_val[lane];
                    du_lanes[lane] += sa * row_val[lane];
                    dv_lanes[lane] += ua * row_dv[lane];
                }
            }
        }
        _ => return Ok(None),
    }
    Ok(finish_partials::<RATIONAL>(
        point, du_lanes, dv_lanes, placement,
    ))
}

fn contract_surface_partials<const N: usize>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
    charge: bool,
) -> Measure<Option<Partials>> {
    let &SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_degree,
        v_degree,
        u_span,
        v_span,
        u,
        v,
        placement,
    } = at_point;
    let mut u_vals = [0.0; N];
    let mut u_slopes = [0.0; N];
    let mut v_vals = [0.0; N];
    let mut v_slopes = [0.0; N];
    if !basis(u_knots, u_degree, u_span, u, &mut u_vals, &mut u_slopes)
        || !basis(v_knots, v_degree, v_span, v, &mut v_vals, &mut v_slopes)
    {
        return Ok(None);
    }
    if charge {
        let work = (u_degree + 1) * (v_degree + 1)
            + (u_degree + 1) * (u_degree + 2)
            + (v_degree + 1) * (v_degree + 2);
        eval.charge(work)?;
    }
    let mut point = [0.0; 4];
    let mut du_lanes = [0.0; 4];
    let mut dv_lanes = [0.0; 4];
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
    let active_rows = u_span - u_degree..=u_span;
    let active_columns = v_span - v_degree..=v_span;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            for (a, row) in rows[active_rows].iter().enumerate() {
                let mut row_val = [0.0; 3];
                let mut row_dv = [0.0; 3];
                for (b, pole) in row[active_columns.clone()].iter().enumerate() {
                    let p = pole.get();
                    let vb = v_vals[b];
                    let sb = v_slopes[b];
                    row_val[0] += vb * p.x;
                    row_val[1] += vb * p.y;
                    row_val[2] += vb * p.z;
                    row_dv[0] += sb * p.x;
                    row_dv[1] += sb * p.y;
                    row_dv[2] += sb * p.z;
                }
                let ua = u_vals[a];
                let sa = u_slopes[a];
                point[0] += ua * row_val[0];
                point[1] += ua * row_val[1];
                point[2] += ua * row_val[2];
                du_lanes[0] += sa * row_val[0];
                du_lanes[1] += sa * row_val[1];
                du_lanes[2] += sa * row_val[2];
                dv_lanes[0] += ua * row_dv[0];
                dv_lanes[1] += ua * row_dv[1];
                dv_lanes[2] += ua * row_dv[2];
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for (a, row) in rows[active_rows].iter().enumerate() {
                let mut row_val = [0.0; 4];
                let mut row_dv = [0.0; 4];
                for (b, pole) in row[active_columns.clone()].iter().enumerate() {
                    let p = pole.point.get();
                    let w = pole.weight.get();
                    if !w.is_normal() {
                        return Ok(None);
                    }
                    let vb = v_vals[b];
                    let sb = v_slopes[b];
                    let hx = p.x * w;
                    let hy = p.y * w;
                    let hz = p.z * w;
                    row_val[0] += vb * hx;
                    row_val[1] += vb * hy;
                    row_val[2] += vb * hz;
                    row_val[3] += vb * w;
                    row_dv[0] += sb * hx;
                    row_dv[1] += sb * hy;
                    row_dv[2] += sb * hz;
                    row_dv[3] += sb * w;
                }
                let ua = u_vals[a];
                let sa = u_slopes[a];
                for lane in 0..4 {
                    point[lane] += ua * row_val[lane];
                    du_lanes[lane] += sa * row_val[lane];
                    dv_lanes[lane] += ua * row_dv[lane];
                }
            }
        }
    }
    Ok(if rational {
        finish_partials::<true>(point, du_lanes, dv_lanes, placement)
    } else {
        finish_partials::<false>(point, du_lanes, dv_lanes, placement)
    })
}

/// Fast binary64 point-only evaluation for a plain NURBS surface of degree at
/// most [`MAX_COLUMN_DEGREE`], skipping derivative recurrences and contraction.
#[cfg(test)]
pub(crate) fn nurbs_surface_point_fast(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
) -> Measure<Option<Point3>> {
    nurbs_surface_point_fast_with_hint(eval, surface, u, v, domain, placement, &mut None)
}

#[cfg(test)]
pub(crate) fn nurbs_surface_point_fast_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Point3>> {
    let [[u0, u1], [v0, v1]] = domain;
    let u = if surface.u_periodic() && !(u0..=u1).contains(&u) {
        u0 + (u - u0).rem_euclid(u1 - u0)
    } else {
        u
    };
    let v = if surface.v_periodic() && !(v0..=v1).contains(&v) {
        v0 + (v - v0).rem_euclid(v1 - v0)
    } else {
        v
    };
    nurbs_surface_point_fast_in_domain_with_hint(eval, surface, u, v, domain, placement, span_hint)
}

/// [`nurbs_surface_point_fast`] after periodic parameters are already wrapped into `domain`,
/// using a mutable `(u_span, v_span)` hint.
pub(crate) fn nurbs_surface_point_fast_in_domain_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Point3>> {
    nurbs_surface_point_fast_in_domain_with_hint_inner(
        eval,
        surface,
        [u, v],
        domain,
        placement,
        span_hint,
        false,
    )
}

/// [`nurbs_surface_point_fast_in_domain_with_hint`] charging full partials work units for parity
/// with callers that previously evaluated `partials`.
pub(crate) fn nurbs_surface_point_fast_in_domain_charging_partials_with_hint(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<Point3>> {
    nurbs_surface_point_fast_in_domain_with_hint_inner(
        eval,
        surface,
        [u, v],
        domain,
        placement,
        span_hint,
        true,
    )
}

fn nurbs_surface_point_fast_in_domain_with_hint_inner(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    [u, v]: [f64; 2],
    [[u0, u1], [v0, v1]]: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
    charge_as_partials: bool,
) -> Measure<Option<Point3>> {
    let (Some(u), Some(v)) = (in_domain(u, [u0, u1]), in_domain(v, [v0, v1])) else {
        return Ok(None);
    };
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    if u_degree > MAX_COLUMN_DEGREE || v_degree > MAX_COLUMN_DEGREE {
        return Ok(None);
    }
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let (mut u_hint, mut v_hint) = match *span_hint {
        Some((uh, vh)) => (Some(uh), Some(vh)),
        None => (None, None),
    };
    let (Some(u_span), Some(v_span)) = (
        span_with_hint(u_knots, u_degree, surface.u_count(), u, &mut u_hint),
        span_with_hint(v_knots, v_degree, surface.v_count(), v, &mut v_hint),
    ) else {
        return Ok(None);
    };
    *span_hint = Some((u_span, v_span));
    let at = SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_degree,
        v_degree,
        u_span,
        v_span,
        u,
        v,
        placement,
    };
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
    match (u_degree, v_degree, rational) {
        (3, 3, false) => contract_surface_point_fixed::<3, 3, 4, 4, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (3, 3, true) => {
            contract_surface_point_fixed::<3, 3, 4, 4, true>(eval, surface, &at, charge_as_partials)
        }
        (3, 2, false) => contract_surface_point_fixed::<3, 2, 4, 3, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (3, 2, true) => {
            contract_surface_point_fixed::<3, 2, 4, 3, true>(eval, surface, &at, charge_as_partials)
        }
        (2, 3, false) => contract_surface_point_fixed::<2, 3, 3, 4, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (2, 3, true) => {
            contract_surface_point_fixed::<2, 3, 3, 4, true>(eval, surface, &at, charge_as_partials)
        }
        (2, 2, false) => contract_surface_point_fixed::<2, 2, 3, 3, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (2, 2, true) => {
            contract_surface_point_fixed::<2, 2, 3, 3, true>(eval, surface, &at, charge_as_partials)
        }
        (1, 3, false) => contract_surface_point_fixed::<1, 3, 2, 4, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (1, 3, true) => {
            contract_surface_point_fixed::<1, 3, 2, 4, true>(eval, surface, &at, charge_as_partials)
        }
        (3, 1, false) => contract_surface_point_fixed::<3, 1, 4, 2, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (3, 1, true) => {
            contract_surface_point_fixed::<3, 1, 4, 2, true>(eval, surface, &at, charge_as_partials)
        }
        (1, 2, false) => contract_surface_point_fixed::<1, 2, 2, 3, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (1, 2, true) => {
            contract_surface_point_fixed::<1, 2, 2, 3, true>(eval, surface, &at, charge_as_partials)
        }
        (2, 1, false) => contract_surface_point_fixed::<2, 1, 3, 2, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (2, 1, true) => {
            contract_surface_point_fixed::<2, 1, 3, 2, true>(eval, surface, &at, charge_as_partials)
        }
        (1, 1, false) => contract_surface_point_fixed::<1, 1, 2, 2, false>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
        (1, 1, true) => {
            contract_surface_point_fixed::<1, 1, 2, 2, true>(eval, surface, &at, charge_as_partials)
        }
        _ if u_degree <= 3 && v_degree <= 3 => {
            contract_surface_point::<4>(eval, surface, &at, charge_as_partials)
        }
        _ => contract_surface_point::<{ MAX_COLUMN_DEGREE + 1 }>(
            eval,
            surface,
            &at,
            charge_as_partials,
        ),
    }
}

fn contract_surface_point_fixed<
    const PU: usize,
    const PV: usize,
    const NU: usize,
    const NV: usize,
    const RATIONAL: bool,
>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
    charge_as_partials: bool,
) -> Measure<Option<Point3>> {
    const {
        assert!(NU == PU + 1);
        assert!(NV == PV + 1);
    }
    let &SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_span,
        v_span,
        u,
        v,
        placement,
        ..
    } = at_point;
    let mut u_vals = [0.0; NU];
    let mut v_vals = [0.0; NV];
    if !eval_basis_values_fixed::<NU, PU>(u_knots, u_span, u, &mut u_vals)
        || !eval_basis_values_fixed::<NV, PV>(v_knots, v_span, v, &mut v_vals)
    {
        return Ok(None);
    }
    let work = if charge_as_partials {
        NU * NV + NU * (NU + 1) + NV * (NV + 1)
    } else {
        NU * NV + NU * NU + NV * NV
    };
    eval.charge(work)?;
    let u_start = u_span - PU;
    let v_start = v_span - PV;
    let at = match (RATIONAL, surface.pole_grid()) {
        (false, NurbsPoleGrid::Polynomial { rows }) => {
            let active_rows = &rows[u_start..=u_span];
            let mut point = [0.0; 3];
            for a in 0..NU {
                let active_cols = &active_rows[a][v_start..=v_span];
                let mut row_val = [0.0; 3];
                for b in 0..NV {
                    let p = active_cols[b].get();
                    let vb = v_vals[b];
                    row_val[0] += vb * p.x;
                    row_val[1] += vb * p.y;
                    row_val[2] += vb * p.z;
                }
                let ua = u_vals[a];
                point[0] += ua * row_val[0];
                point[1] += ua * row_val[1];
                point[2] += ua * row_val[2];
            }
            Point3::new(point[0], point[1], point[2])
        }
        (true, NurbsPoleGrid::Rational { rows }) => {
            let active_rows = &rows[u_start..=u_span];
            let mut point = [0.0; 4];
            for a in 0..NU {
                let active_cols = &active_rows[a][v_start..=v_span];
                let mut row_val = [0.0; 4];
                for b in 0..NV {
                    let pole = &active_cols[b];
                    let p = pole.point.get();
                    let w = pole.weight.get();
                    if !w.is_normal() {
                        return Ok(None);
                    }
                    let vb = v_vals[b];
                    row_val[0] += vb * (p.x * w);
                    row_val[1] += vb * (p.y * w);
                    row_val[2] += vb * (p.z * w);
                    row_val[3] += vb * w;
                }
                let ua = u_vals[a];
                for lane in 0..4 {
                    point[lane] += ua * row_val[lane];
                }
            }
            let weight = point[3];
            if !weight.is_normal() {
                return Ok(None);
            }
            let inv_w = 1.0 / weight;
            if !inv_w.is_normal() {
                return Ok(None);
            }
            Point3::new(point[0] * inv_w, point[1] * inv_w, point[2] * inv_w)
        }
        _ => return Ok(None),
    };
    if !at.is_finite() {
        return Ok(None);
    }
    Ok(Some(placement.point(at)))
}

fn contract_surface_point<const N: usize>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
    charge_as_partials: bool,
) -> Measure<Option<Point3>> {
    let &SurfaceEvalPoint {
        u_knots,
        v_knots,
        u_degree,
        v_degree,
        u_span,
        v_span,
        u,
        v,
        placement,
    } = at_point;
    let mut u_vals = [0.0; N];
    let mut v_vals = [0.0; N];
    if !basis_values_only(u_knots, u_degree, u_span, u, &mut u_vals)
        || !basis_values_only(v_knots, v_degree, v_span, v, &mut v_vals)
    {
        return Ok(None);
    }
    let extra = usize::from(charge_as_partials);
    let work = (u_degree + 1) * (v_degree + 1)
        + (u_degree + 1) * (u_degree + 1 + extra)
        + (v_degree + 1) * (v_degree + 1 + extra);
    eval.charge(work)?;
    let active_rows = u_span - u_degree..=u_span;
    let active_columns = v_span - v_degree..=v_span;
    let at = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let mut point = [0.0; 3];
            for (a, row) in rows[active_rows].iter().enumerate() {
                let mut row_val = [0.0; 3];
                for (b, pole) in row[active_columns.clone()].iter().enumerate() {
                    let p = pole.get();
                    let vb = v_vals[b];
                    row_val[0] += vb * p.x;
                    row_val[1] += vb * p.y;
                    row_val[2] += vb * p.z;
                }
                let ua = u_vals[a];
                point[0] += ua * row_val[0];
                point[1] += ua * row_val[1];
                point[2] += ua * row_val[2];
            }
            Point3::new(point[0], point[1], point[2])
        }
        NurbsPoleGrid::Rational { rows } => {
            let mut point = [0.0; 4];
            for (a, row) in rows[active_rows].iter().enumerate() {
                let mut row_val = [0.0; 4];
                for (b, pole) in row[active_columns.clone()].iter().enumerate() {
                    let p = pole.point.get();
                    let w = pole.weight.get();
                    if !w.is_normal() {
                        return Ok(None);
                    }
                    let vb = v_vals[b];
                    row_val[0] += vb * (p.x * w);
                    row_val[1] += vb * (p.y * w);
                    row_val[2] += vb * (p.z * w);
                    row_val[3] += vb * w;
                }
                let ua = u_vals[a];
                for lane in 0..4 {
                    point[lane] += ua * row_val[lane];
                }
            }
            let weight = point[3];
            if !weight.is_normal() {
                return Ok(None);
            }
            let inv_w = 1.0 / weight;
            if !inv_w.is_normal() {
                return Ok(None);
            }
            Point3::new(point[0] * inv_w, point[1] * inv_w, point[2] * inv_w)
        }
    };
    if !at.is_finite() {
        return Ok(None);
    }
    Ok(Some(placement.point(at)))
}

/// Fast binary64 point and first derivative for a NURBS curve of degree at
/// most [`MAX_COLUMN_DEGREE`], returning `None` on range loss or higher degree.
pub(crate) fn nurbs_curve_point_and_tangent_fast(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    t: f64,
    placement: Placement,
) -> Measure<Option<(Point3, Vector3)>> {
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return Ok(None);
    };
    if degree > MAX_COLUMN_DEGREE {
        return Ok(None);
    }
    let knots = curve.knots();
    let count = curve.pole_count();
    let Some(low) = knots.get(degree).copied() else {
        return Ok(None);
    };
    let Some(high) = knots.get(count).copied() else {
        return Ok(None);
    };
    let t = if curve.periodic() && !(low..=high).contains(&t) {
        low + (t - low).rem_euclid(high - low)
    } else {
        t
    };
    let Some(span_idx) = span(knots, degree, count, t) else {
        return Ok(None);
    };
    let mut vals: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
    let mut slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
    if !basis(knots, degree, span_idx, t, &mut vals, &mut slopes) {
        return Ok(None);
    }
    eval.charge((degree + 1) * (degree + 2))?;
    let poles = curve.pole_rows();
    let (at, tangent) = match poles {
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Polynomial { points } => {
            let mut p = [0.0; 3];
            let mut d = [0.0; 3];
            for r in 0..=degree {
                let Some(pole) = points.get(span_idx + r - degree) else {
                    return Ok(None);
                };
                let pole = pole.get();
                let vr = vals[r];
                let sr = slopes[r];
                p[0] += vr * pole.x;
                p[1] += vr * pole.y;
                p[2] += vr * pole.z;
                d[0] += sr * pole.x;
                d[1] += sr * pole.y;
                d[2] += sr * pole.z;
            }
            (
                Point3::new(p[0], p[1], p[2]),
                Vector3::new(d[0], d[1], d[2]),
            )
        }
        cadmpeg_ir::geometry::nurbs::NurbsPoles3::Rational { points } => {
            let mut point = [0.0; 4];
            let mut deriv = [0.0; 4];
            for r in 0..=degree {
                let Some(pole) = points.get(span_idx + r - degree) else {
                    return Ok(None);
                };
                let weight = pole.weight.get();
                if !weight.is_normal() {
                    return Ok(None);
                }
                let pt = pole.point.get();
                let homog = [pt.x * weight, pt.y * weight, pt.z * weight, weight];
                let vr = vals[r];
                let sr = slopes[r];
                for lane in 0..4 {
                    point[lane] += vr * homog[lane];
                    deriv[lane] += sr * homog[lane];
                }
            }
            let total_weight = point[3];
            if !total_weight.is_normal() {
                return Ok(None);
            }
            let inv_w = 1.0 / total_weight;
            if !inv_w.is_normal() {
                return Ok(None);
            }
            let at = Point3::new(point[0] * inv_w, point[1] * inv_w, point[2] * inv_w);
            let tangent = Vector3::new(
                (deriv[0] - at.x * deriv[3]) * inv_w,
                (deriv[1] - at.y * deriv[3]) * inv_w,
                (deriv[2] - at.z * deriv[3]) * inv_w,
            );
            (at, tangent)
        }
    };
    if !(at.x.is_finite()
        && at.y.is_finite()
        && at.z.is_finite()
        && tangent.x.is_finite()
        && tangent.y.is_finite()
        && tangent.z.is_finite())
    {
        return Ok(None);
    }
    Ok(Some((placement.point(at), placement.vector(tangent))))
}

/// Conservative relative error ceiling for binary64 power-basis evaluation
/// (2× margin beneath the `1e-12` relative rounding bound, no FMA).
const POWER_MAX_REL_ERR: f64 = 5.0e-13;

/// Maximum ratio `w_max / w_min` admitted for rational span-power evaluation.
const POWER_WEIGHT_RATIO_LIMIT: f64 = 64.0;

/// Minimum non-zero lane magnitude relative to span pole scale required to
/// guarantee `LaneProductSums` does not trigger a coordinate-lane replay.
const PCURVE_REPLAY_AVOID_RATIO: f64 = 1.0e-9;

/// Knot span index and binary search step count matching
/// `cadmpeg_ir::eval::basis::bspline_span_counting`.
pub(crate) fn find_nurbs_span_counting(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
) -> Option<(usize, usize)> {
    let required = count.checked_add(degree)?.checked_add(1)?;
    if count <= degree || knots.len() < required {
        return None;
    }
    if t >= knots[count] {
        return Some((count - 1, 0));
    }
    if t <= knots[degree] || count - degree == 1 {
        return Some((degree, 0));
    }
    let mut lo = degree;
    let mut hi = count;
    let mut steps = 0_usize;
    while lo < hi {
        steps += 1;
        let mid = usize::midpoint(lo, hi);
        if t < knots[mid] {
            hi = mid;
        } else if t >= knots[mid + 1] {
            lo = mid + 1;
        } else {
            return Some((mid, steps));
        }
    }
    Some((lo, steps))
}

/// Exact binary-search step count that `bspline_span_counting` takes for any
/// interior parameter strictly inside `span_idx` (`knots[degree] < t < knots[count]`).
const fn span_interior_steps(degree: usize, count: usize, span_idx: usize) -> usize {
    if count <= degree + 1 {
        return 0;
    }
    let mut lo = degree;
    let mut hi = count;
    let mut steps = 0_usize;
    while lo < hi {
        steps += 1;
        let mid = lo + (hi - lo) / 2;
        if span_idx < mid {
            hi = mid;
        } else if span_idx > mid {
            lo = mid + 1;
        } else {
            return steps;
        }
    }
    steps
}

/// Exact work units charged by `cadmpeg_ir::eval::pcurve_point_and_tangent`
/// (and `pcurve_uv` under a work slice) for a non-cancelling polynomial NURBS
/// pcurve of degree `1..=3` with `steps` span-search iterations.
///
/// For polynomial pcurves (`w = 1`), the derivative basis sums vanish so the
/// weight lane replays once in each of the first- and second-derivative sums
/// (`+(degree + 1)` each), while `PcurveSpanPower::sample` rejects any point
/// whose coordinate value, first derivative, or second derivative could trigger
/// a coordinate-lane replay in `LaneProductSums`.
const fn nurbs_pcurve_eval_work(degree: usize, steps: usize) -> Option<usize> {
    let fixed = match degree {
        1 => 2,
        2 => 68 + 6,
        3 => 99 + 8,
        _ => return None,
    };
    steps.checked_add(fixed)
}

/// Precomputed binary64 Horner power coefficients for one knot span of a
/// polynomial 2D NURBS pcurve (degree `1..=3`), guarded to stay strictly
/// within `1e-12` relative error of the exact reference evaluator (no FMA) and
/// to match its exact `WorkBudget` debit.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PcurveSpanPower {
    span: usize,
    usable: bool,
    low: f64,
    high: f64,
    scale: f64,
    degree: usize,
    reference: [f64; 2],
    /// `[u_off, v_off]` polynomial coefficients in `tau`, lowest power first.
    point: [[f64; 2]; 4],
    /// First derivative of `point` with respect to parameter `t`.
    along: [[f64; 2]; 3],
    /// Second derivative of `point` with respect to parameter `t`.
    accel: [[f64; 2]; 2],
    /// Conservative L1 magnitude bounds for cancellation checks.
    point_bound: [f64; 2],
    along_bound: [f64; 2],
    /// Maximum absolute pole coordinate per axis in this span (for exact
    /// `LaneProductSums` replay-avoidance checks on degree `2..=3`).
    max_abs_pole: [f64; 2],
    domain_low: f64,
    domain_high: f64,
    interior_steps: usize,
    last_span: bool,
}

impl PcurveSpanPower {
    pub(crate) fn unusable(span: usize, low: f64, high: f64, last_span: bool) -> Self {
        Self {
            span,
            usable: false,
            low,
            high,
            scale: 0.0,
            degree: 0,
            reference: [0.0; 2],
            point: [[0.0; 2]; 4],
            along: [[0.0; 2]; 3],
            accel: [[0.0; 2]; 2],
            point_bound: [0.0; 2],
            along_bound: [0.0; 2],
            max_abs_pole: [0.0; 2],
            domain_low: 0.0,
            domain_high: 0.0,
            interior_steps: 0,
            last_span,
        }
    }

    #[inline]
    pub(crate) fn contains(&self, t: f64) -> bool {
        t >= self.low && (t < self.high || (self.last_span && t == self.high))
    }

    #[inline]
    pub(crate) fn work_charge(&self, t: f64) -> Option<usize> {
        let steps = if t <= self.domain_low || t >= self.domain_high {
            0
        } else {
            self.interior_steps
        };
        nurbs_pcurve_eval_work(self.degree, steps)
    }

    pub(crate) fn of(
        nurbs: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
        span_idx: usize,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;

        let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
            return None;
        };
        let degree = usize::try_from(nurbs.degree()).ok()?;
        if degree == 0 || degree > 3 {
            return None;
        }
        let knots = nurbs.knots().as_slice();
        let count = points.len();
        if count <= degree || span_idx < degree || span_idx >= count {
            return None;
        }
        let low = *knots.get(span_idx)?;
        let high = *knots.get(span_idx + 1)?;
        if !(low.is_finite() && high.is_finite() && low < high) {
            return None;
        }
        let scale = 1.0 / (high - low);
        if !scale.is_normal() {
            return None;
        }
        let basis = span_basis(knots, degree, span_idx)?;
        let base = span_idx.checked_sub(degree)?;
        let last_span = span_idx == count - 1;
        let mut b_abs = [0.0_f64; 4];
        for (dst, row) in b_abs.iter_mut().zip(basis.iter()).take(degree + 1) {
            let mut sum = 0.0;
            for coeff in row.iter().take(degree + 1) {
                sum += coeff.abs();
            }
            *dst = sum;
        }

        let start = points.get(base)?.get();
        let reference = [start.u, start.v];
        let mut point = [[0.0_f64; 2]; 4];
        let mut point_bound = [0.0_f64; 2];
        let mut along_bound = [0.0_f64; 2];
        let mut max_abs_pole = [0.0_f64; 2];
        for r in 0..=degree {
            let p = points.get(base + r)?.get();
            max_abs_pole[0] = max_abs_pole[0].max(p.u.abs());
            max_abs_pole[1] = max_abs_pole[1].max(p.v.abs());
            let du = p.u - reference[0];
            let dv = p.v - reference[1];
            point_bound[0] += b_abs[r] * du.abs();
            point_bound[1] += b_abs[r] * dv.abs();
            for power in 0..=degree {
                let c = basis[r][power];
                point[power][0] += c * du;
                point[power][1] += c * dv;
            }
            for power in 0..degree {
                let order = f64_from_index(power + 1)? * scale;
                let cd = (order * basis[r][power + 1]).abs();
                along_bound[0] += cd * du.abs();
                along_bound[1] += cd * dv.abs();
            }
        }

        let mut along = [[0.0_f64; 2]; 3];
        for power in 0..degree {
            let order = f64_from_index(power + 1)? * scale;
            along[power][0] = order * point[power + 1][0];
            along[power][1] = order * point[power + 1][1];
        }
        let scale_sq = scale * scale;
        let accel = [
            [2.0 * scale_sq * point[2][0], 2.0 * scale_sq * point[2][1]],
            [6.0 * scale_sq * point[3][0], 6.0 * scale_sq * point[3][1]],
        ];

        // Convert conservative L1 basis + Horner coefficient bounds directly
        // into absolute rounding error bounds (eps-scaled, no FMA).
        let mut p_err = [0.0_f64; 2];
        let mut d_err = [0.0_f64; 2];
        for lane in 0..2 {
            let mut h_p = 0.0_f64;
            for row in &point {
                h_p += row[lane].abs();
            }
            let mut h_d = 0.0_f64;
            for row in &along {
                h_d += row[lane].abs();
            }
            p_err[lane] = f64::EPSILON * (8.0 * h_p + 16.0 * point_bound[lane]);
            d_err[lane] = f64::EPSILON * (8.0 * h_d + 16.0 * along_bound[lane]);
        }

        let mut finite = reference[0].is_finite()
            && reference[1].is_finite()
            && scale_sq.is_finite()
            && max_abs_pole[0].is_finite()
            && max_abs_pole[1].is_finite();
        for lane in 0..2 {
            finite &= p_err[lane].is_finite() && d_err[lane].is_finite();
        }
        for row in &point {
            for val in row {
                finite &= val.is_finite();
            }
        }
        for row in &along {
            for val in row {
                finite &= val.is_finite();
            }
        }
        for row in &accel {
            for val in row {
                finite &= val.is_finite();
            }
        }
        let domain_low = *knots.get(degree)?;
        let domain_high = *knots.get(count)?;
        let interior_steps = span_interior_steps(degree, count, span_idx);
        finite.then_some(Self {
            span: span_idx,
            usable: true,
            low,
            high,
            scale,
            degree,
            reference,
            point,
            along,
            accel,
            point_bound: p_err,
            along_bound: d_err,
            max_abs_pole,
            domain_low,
            domain_high,
            interior_steps,
            last_span,
        })
    }

    #[inline]
    pub(crate) fn sample(&self, t: f64) -> Option<([f64; 2], [f64; 2])> {
        if !self.usable {
            return None;
        }
        let tau = (t - self.low) * self.scale;
        let horner = |lane: usize| {
            ((self.point[3][lane] * tau + self.point[2][lane]) * tau + self.point[1][lane]) * tau
                + self.point[0][lane]
        };
        let slope = |lane: usize| {
            (self.along[2][lane] * tau + self.along[1][lane]) * tau + self.along[0][lane]
        };
        let [ru, rv] = self.reference;
        let ou = horner(0);
        let ov = horner(1);
        let u = ru + ou;
        let v = rv + ov;
        let du = slope(0);
        let dv = slope(1);
        if !(u.is_finite() && v.is_finite() && du.is_finite() && dv.is_finite()) {
            return None;
        }
        if self.point_bound[0] != 0.0
            && 8.0 * f64::EPSILON * ru.abs() + self.point_bound[0] > POWER_MAX_REL_ERR * u.abs()
        {
            return None;
        }
        if self.point_bound[1] != 0.0
            && 8.0 * f64::EPSILON * rv.abs() + self.point_bound[1] > POWER_MAX_REL_ERR * v.abs()
        {
            return None;
        }
        if self.along_bound[0] != 0.0 && self.along_bound[0] > POWER_MAX_REL_ERR * du.abs() {
            return None;
        }
        if self.along_bound[1] != 0.0 && self.along_bound[1] > POWER_MAX_REL_ERR * dv.abs() {
            return None;
        }
        // For degree 2..=3, `pcurve_point_and_tangent` (and `pcurve_uv` under a
        // work slice) evaluates point, first derivative, and second derivative
        // through `LaneProductSums`, which adds `+(degree + 1)` work whenever a
        // non-zero lane cancels below `eps * largest`. Reject any sample where
        // a coordinate lane could trigger a replay so our debit matches the
        // reference evaluator exactly.
        if self.degree >= 2 {
            let d2u = self.accel[1][0] * tau + self.accel[0][0];
            let d2v = self.accel[1][1] * tau + self.accel[0][1];
            let scale_sq = self.scale * self.scale;
            if self.max_abs_pole[0] > 0.0
                && (u.abs() <= PCURVE_REPLAY_AVOID_RATIO * self.max_abs_pole[0]
                    || du.abs() <= PCURVE_REPLAY_AVOID_RATIO * self.scale * self.max_abs_pole[0]
                    || d2u.abs() <= PCURVE_REPLAY_AVOID_RATIO * scale_sq * self.max_abs_pole[0])
            {
                return None;
            }
            if self.max_abs_pole[1] > 0.0
                && (v.abs() <= PCURVE_REPLAY_AVOID_RATIO * self.max_abs_pole[1]
                    || dv.abs() <= PCURVE_REPLAY_AVOID_RATIO * self.scale * self.max_abs_pole[1]
                    || d2v.abs() <= PCURVE_REPLAY_AVOID_RATIO * scale_sq * self.max_abs_pole[1])
            {
                return None;
            }
        }
        Some(([u, v], [du, dv]))
    }
}

/// Unwrap transparent `Trimmed` wrappers around a NURBS pcurve, returning the
/// inner NURBS and the wrapper depth to enter for recursion-limit parity.
fn unwrap_nurbs_pcurve(
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
) -> Option<(&cadmpeg_ir::geometry::pcurve::PcurveNurbs, usize)> {
    use cadmpeg_ir::geometry::pcurve::PcurveGeometry;

    let mut current = geometry;
    let mut depth = 1_usize;
    loop {
        match current {
            PcurveGeometry::Nurbs { nurbs } => return Some((nurbs, depth)),
            PcurveGeometry::Trimmed(trimmed) => {
                depth = depth.checked_add(1)?;
                current = trimmed.basis();
            }
            _ => return None,
        }
    }
}

/// Fast binary64 point and optional tangent evaluation for a NURBS pcurve
/// (degree `1..=3`), reusing `cache` across samples in the same knot span.
/// Charges the exact same `WorkBudget` units as
/// `cadmpeg_ir::eval::pcurve_point_and_tangent` and returns `Ok(None)` without
/// charging whenever the exact fallback should run.
pub(crate) fn pcurve_fast_eval(
    eval: &Eval<'_, '_>,
    geometry: &cadmpeg_ir::geometry::pcurve::PcurveGeometry,
    t: f64,
    need_tangent: bool,
    cache: &mut Option<PcurveSpanPower>,
) -> Measure<Option<([f64; 2], [f64; 2])>> {
    if !t.is_finite() {
        return Ok(None);
    }
    let Some((nurbs, depth_count)) = unwrap_nurbs_pcurve(geometry) else {
        return Ok(None);
    };
    if nurbs.periodic() {
        return Ok(None);
    }
    let Ok(degree) = usize::try_from(nurbs.degree()) else {
        return Ok(None);
    };
    if degree == 0 || degree > 3 {
        return Ok(None);
    }
    let knots = nurbs.knots().as_slice();
    let count = nurbs.pole_rows().count();
    let Some(low) = knots.get(degree).copied() else {
        return Ok(None);
    };
    let Some(high) = knots.get(count).copied() else {
        return Ok(None);
    };
    if !(low..=high).contains(&t) {
        return Ok(None);
    }
    let mut guards = [None, None, None, None];
    if depth_count > guards.len() {
        return Ok(None);
    }
    for slot in guards.iter_mut().take(depth_count) {
        let Ok(guard) = eval.ctx.enter_nested("IR pcurve evaluation depth") else {
            return Ok(None);
        };
        *slot = Some(guard);
    }
    let need_rebuild = cache.as_ref().is_none_or(|p| !p.contains(t));
    if need_rebuild {
        let Some((span_idx, _)) = find_nurbs_span_counting(knots, degree, count, t) else {
            return Ok(None);
        };
        if cache.as_ref().is_none_or(|p| p.span != span_idx) {
            let built = PcurveSpanPower::of(nurbs, span_idx).unwrap_or_else(|| {
                let s_low = knots.get(span_idx).copied().unwrap_or(0.0);
                let s_high = knots.get(span_idx + 1).copied().unwrap_or(0.0);
                PcurveSpanPower::unusable(span_idx, s_low, s_high, span_idx + 1 == count)
            });
            *cache = Some(built);
        }
    }
    let Some(power) = cache.as_ref().filter(|p| p.usable) else {
        return Ok(None);
    };
    let Some(work) = power.work_charge(t) else {
        return Ok(None);
    };
    if eval.work.remaining() < work {
        return Ok(None);
    }
    let Some(result) = power.sample(t) else {
        return Ok(None);
    };
    let result = if need_tangent {
        result
    } else {
        (result.0, [0.0; 2])
    };
    drop(guards);
    eval.charge(work)?;
    Ok(Some(result))
}

/// Precomputed binary64 Horner power coefficients for one knot span of a 3D
/// NURBS curve (degree `1..=3`), guarded to stay strictly within `1e-12`
/// relative error of the exact reference evaluator (no FMA).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveSpanPower {
    span: usize,
    usable: bool,
    low: f64,
    high: f64,
    scale: f64,
    degree: usize,
    rational: bool,
    reference: [f64; 3],
    /// `[x_off, y_off, z_off, w]` polynomial coefficients in `tau`, lowest power first.
    point: [[f64; 4]; 4],
    /// Derivative of `point` with respect to parameter `t`.
    along: [[f64; 4]; 3],
    /// Conservative L1 magnitude bounds for cancellation checks.
    point_bound: [f64; 4],
    along_bound: [f64; 4],
    min_weight: f64,
    last_span: bool,
}

impl CurveSpanPower {
    pub(crate) fn unusable(span: usize, low: f64, high: f64, last_span: bool) -> Self {
        Self {
            span,
            usable: false,
            low,
            high,
            scale: 0.0,
            degree: 0,
            rational: false,
            reference: [0.0; 3],
            point: [[0.0; 4]; 4],
            along: [[0.0; 4]; 3],
            point_bound: [0.0; 4],
            along_bound: [0.0; 4],
            min_weight: 0.0,
            last_span,
        }
    }

    #[inline]
    pub(crate) fn contains(&self, t: f64) -> bool {
        t >= self.low && (t < self.high || (self.last_span && t == self.high))
    }

    pub(crate) fn of(
        curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        span_idx: usize,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::nurbs::NurbsPoles3;

        let degree = usize::try_from(curve.degree()).ok()?;
        if degree == 0 || degree > 3 {
            return None;
        }
        let knots = curve.knots();
        let count = curve.pole_count();
        if count <= degree || span_idx < degree || span_idx >= count {
            return None;
        }
        let low = *knots.get(span_idx)?;
        let high = *knots.get(span_idx + 1)?;
        if !(low.is_finite() && high.is_finite() && low < high) {
            return None;
        }
        let scale = 1.0 / (high - low);
        if !scale.is_normal() {
            return None;
        }
        let basis = span_basis(knots, degree, span_idx)?;
        let base = span_idx.checked_sub(degree)?;
        let last_span = span_idx == count - 1;
        let mut b_abs = [0.0_f64; 4];
        for (dst, row) in b_abs.iter_mut().zip(basis.iter()).take(degree + 1) {
            let mut sum = 0.0;
            for coeff in row.iter().take(degree + 1) {
                sum += coeff.abs();
            }
            *dst = sum;
        }

        let mut point = [[0.0_f64; 4]; 4];
        let mut point_bound = [0.0_f64; 4];
        let mut along_bound = [0.0_f64; 4];
        let (reference, rational, min_weight) = match curve.pole_rows() {
            NurbsPoles3::Polynomial { points } => {
                let start = points.get(base)?.get();
                let reference = [start.x, start.y, start.z];
                for r in 0..=degree {
                    let p = points.get(base + r)?.get();
                    let dx = p.x - reference[0];
                    let dy = p.y - reference[1];
                    let dz = p.z - reference[2];
                    point_bound[0] += b_abs[r] * dx.abs();
                    point_bound[1] += b_abs[r] * dy.abs();
                    point_bound[2] += b_abs[r] * dz.abs();
                    for power in 0..=degree {
                        let c = basis[r][power];
                        point[power][0] += c * dx;
                        point[power][1] += c * dy;
                        point[power][2] += c * dz;
                    }
                    for power in 0..degree {
                        let order = f64_from_index(power + 1)? * scale;
                        let cd = (order * basis[r][power + 1]).abs();
                        along_bound[0] += cd * dx.abs();
                        along_bound[1] += cd * dy.abs();
                        along_bound[2] += cd * dz.abs();
                    }
                }
                (reference, false, 1.0)
            }
            NurbsPoles3::Rational { points } => {
                let first = points.get(base)?;
                let w0 = first.weight.get();
                if !(w0 > 0.0 && w0.is_normal()) {
                    return None;
                }
                let start = first.point.get();
                let reference = [start.x, start.y, start.z];
                let mut w_min = w0;
                let mut w_max = w0;
                for r in 0..=degree {
                    let pole = points.get(base + r)?;
                    let w = pole.weight.get();
                    if !(w > 0.0 && w.is_normal()) {
                        return None;
                    }
                    w_min = w_min.min(w);
                    w_max = w_max.max(w);
                    if w_max > POWER_WEIGHT_RATIO_LIMIT * w_min {
                        return None;
                    }
                    let p = pole.point.get();
                    let nx = w * (p.x - reference[0]);
                    let ny = w * (p.y - reference[1]);
                    let nz = w * (p.z - reference[2]);
                    let rx_scale = w * (p.x.abs() + reference[0].abs());
                    let ry_scale = w * (p.y.abs() + reference[1].abs());
                    let rz_scale = w * (p.z.abs() + reference[2].abs());
                    point_bound[0] += b_abs[r] * (nx.abs() + rx_scale);
                    point_bound[1] += b_abs[r] * (ny.abs() + ry_scale);
                    point_bound[2] += b_abs[r] * (nz.abs() + rz_scale);
                    point_bound[3] += b_abs[r] * w;
                    for power in 0..=degree {
                        let c = basis[r][power];
                        point[power][0] += c * nx;
                        point[power][1] += c * ny;
                        point[power][2] += c * nz;
                        point[power][3] += c * w;
                    }
                    for power in 0..degree {
                        let order = f64_from_index(power + 1)? * scale;
                        let cd = (order * basis[r][power + 1]).abs();
                        along_bound[0] += cd * (nx.abs() + rx_scale);
                        along_bound[1] += cd * (ny.abs() + ry_scale);
                        along_bound[2] += cd * (nz.abs() + rz_scale);
                        along_bound[3] += cd * w;
                    }
                }
                (reference, true, w_min)
            }
        };

        let mut along = [[0.0_f64; 4]; 3];
        for power in 0..degree {
            let order = f64_from_index(power + 1)? * scale;
            along[power][0] = order * point[power + 1][0];
            along[power][1] = order * point[power + 1][1];
            along[power][2] = order * point[power + 1][2];
            if rational {
                along[power][3] = order * point[power + 1][3];
            }
        }

        // Convert conservative L1 basis + Horner coefficient bounds directly
        // into absolute rounding error bounds (eps-scaled, no FMA).
        let mut p_err = [0.0_f64; 4];
        let mut d_err = [0.0_f64; 4];
        for lane in 0..4 {
            let mut h_p = 0.0_f64;
            for row in &point {
                h_p += row[lane].abs();
            }
            let mut h_d = 0.0_f64;
            for row in &along {
                h_d += row[lane].abs();
            }
            p_err[lane] = f64::EPSILON * (8.0 * h_p + 16.0 * point_bound[lane]);
            d_err[lane] = f64::EPSILON * (8.0 * h_d + 16.0 * along_bound[lane]);
        }

        let mut finite =
            reference[0].is_finite() && reference[1].is_finite() && reference[2].is_finite();
        for lane in 0..4 {
            finite &= p_err[lane].is_finite() && d_err[lane].is_finite();
        }
        for row in &point {
            for val in row {
                finite &= val.is_finite();
            }
        }
        for row in &along {
            for val in row {
                finite &= val.is_finite();
            }
        }
        finite.then_some(Self {
            span: span_idx,
            usable: true,
            low,
            high,
            scale,
            degree,
            rational,
            reference,
            point,
            along,
            point_bound: p_err,
            along_bound: d_err,
            min_weight,
            last_span,
        })
    }

    #[inline]
    pub(crate) fn span_index(&self) -> usize {
        self.span
    }

    #[inline]
    pub(crate) fn is_usable(&self) -> bool {
        self.usable
    }

    #[inline]
    pub(crate) fn sample_point_local(&self, t: f64) -> Option<(Point3, f64)> {
        if !self.usable {
            return None;
        }
        let tau = (t - self.low) * self.scale;
        let horner = |lane: usize| {
            ((self.point[3][lane] * tau + self.point[2][lane]) * tau + self.point[1][lane]) * tau
                + self.point[0][lane]
        };
        let [rx, ry, rz] = self.reference;
        if !self.rational {
            let x = rx + horner(0);
            let y = ry + horner(1);
            let z = rz + horner(2);
            if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                return None;
            }
            let mut err_l1 = 0.0;
            for (axis, (val, r)) in [(x, rx), (y, ry), (z, rz)].into_iter().enumerate() {
                let err = 8.0 * f64::EPSILON * r.abs() + self.point_bound[axis];
                if self.point_bound[axis] != 0.0 && err > POWER_MAX_REL_ERR * val.abs() {
                    return None;
                }
                err_l1 += err;
            }
            return err_l1.is_finite().then_some((Point3::new(x, y, z), err_l1));
        }
        let weight = horner(3);
        if !(weight.is_normal() && weight >= 0.5 * self.min_weight) {
            return None;
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return None;
        }
        let ox = horner(0) * inv_w;
        let oy = horner(1) * inv_w;
        let oz = horner(2) * inv_w;
        let px = rx + ox;
        let py = ry + oy;
        let pz = rz + oz;
        if !(px.is_finite() && py.is_finite() && pz.is_finite()) {
            return None;
        }
        let mut err_l1 = 0.0;
        for (axis, ((val, off), ref_val)) in [((px, ox), rx), ((py, oy), ry), ((pz, oz), rz)]
            .into_iter()
            .enumerate()
        {
            let err = 8.0 * f64::EPSILON * ref_val.abs()
                + (self.point_bound[axis] + off.abs() * self.point_bound[3]) * inv_w;
            if self.point_bound[axis] != 0.0 && err > POWER_MAX_REL_ERR * val.abs() {
                return None;
            }
            err_l1 += err;
        }
        err_l1
            .is_finite()
            .then_some((Point3::new(px, py, pz), err_l1))
    }

    #[inline]
    pub(crate) fn sample_speeds_batch<const K: usize>(
        &self,
        xs: &[f64; K],
        placement: Placement,
    ) -> Option<[f64; K]> {
        if !self.usable {
            return None;
        }
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.low) * self.scale;
        }
        let horner_lane = |lane: usize| -> [f64; K] {
            let c0 = self.point[0][lane];
            let c1 = self.point[1][lane];
            let c2 = self.point[2][lane];
            let c3 = self.point[3][lane];
            let mut out = [0.0; K];
            for i in 0..K {
                let t = tau[i];
                out[i] = ((c3 * t + c2) * t + c1) * t + c0;
            }
            out
        };
        let slope_lane = |lane: usize| -> [f64; K] {
            let c0 = self.along[0][lane];
            let c1 = self.along[1][lane];
            let c2 = self.along[2][lane];
            let mut out = [0.0; K];
            for i in 0..K {
                let t = tau[i];
                out[i] = (c2 * t + c1) * t + c0;
            }
            out
        };
        let mut speeds = [0.0; K];
        if !self.rational {
            let ax = slope_lane(0);
            let ay = slope_lane(1);
            let az = slope_lane(2);
            for i in 0..K {
                let (dx, dy, dz) = (ax[i], ay[i], az[i]);
                if !(dx.is_finite() && dy.is_finite() && dz.is_finite()) {
                    return None;
                }
                for (axis, dval) in [dx, dy, dz].into_iter().enumerate() {
                    if self.along_bound[axis] != 0.0
                        && self.along_bound[axis] > POWER_MAX_REL_ERR * dval.abs()
                    {
                        return None;
                    }
                }
                let speed = placement.vector(Vector3::new(dx, dy, dz)).norm();
                if !speed.is_finite() {
                    return None;
                }
                speeds[i] = speed;
            }
            return Some(speeds);
        }
        let pw = horner_lane(3);
        let mut inv_w = [0.0; K];
        for i in 0..K {
            if !(pw[i].is_normal() && pw[i] >= 0.5 * self.min_weight) {
                return None;
            }
            let iw = 1.0 / pw[i];
            if !iw.is_normal() {
                return None;
            }
            inv_w[i] = iw;
        }
        let px = horner_lane(0);
        let py = horner_lane(1);
        let pz = horner_lane(2);
        let ax = slope_lane(0);
        let ay = slope_lane(1);
        let az = slope_lane(2);
        let aw = slope_lane(3);
        for i in 0..K {
            let iw = inv_w[i];
            let ox = px[i] * iw;
            let oy = py[i] * iw;
            let oz = pz[i] * iw;
            let wd = aw[i];
            let dx = (ax[i] - ox * wd) * iw;
            let dy = (ay[i] - oy * wd) * iw;
            let dz = (az[i] - oz * wd) * iw;
            if !(dx.is_finite() && dy.is_finite() && dz.is_finite()) {
                return None;
            }
            for (axis, (dval, off)) in [(dx, ox), (dy, oy), (dz, oz)].into_iter().enumerate() {
                if self.along_bound[axis] != 0.0 || self.along_bound[3] != 0.0 {
                    let err = (self.along_bound[axis]
                        + off.abs() * self.along_bound[3]
                        + (self.point_bound[axis] * iw) * wd.abs())
                        * iw
                        + dval.abs() * (self.point_bound[3] * iw);
                    if err > POWER_MAX_REL_ERR * dval.abs() {
                        return None;
                    }
                }
            }
            let speed = placement.vector(Vector3::new(dx, dy, dz)).norm();
            if !speed.is_finite() {
                return None;
            }
            speeds[i] = speed;
        }
        Some(speeds)
    }

    /// Evaluate local position and first derivative in pure IEEE-754 binary64
    /// Horner form (no FMA), guarded by the `5e-13` reference-scale L1 error
    /// bound for both position and derivative.
    #[inline]
    pub(crate) fn point_and_tangent(&self, t: f64) -> Option<(Point3, Vector3)> {
        self.sample_local(t)
    }

    #[inline]
    pub(crate) fn sample_local(&self, t: f64) -> Option<(Point3, Vector3)> {
        if !self.usable {
            return None;
        }
        let tau = (t - self.low) * self.scale;
        let horner = |lane: usize| {
            ((self.point[3][lane] * tau + self.point[2][lane]) * tau + self.point[1][lane]) * tau
                + self.point[0][lane]
        };
        let slope = |lane: usize| {
            (self.along[2][lane] * tau + self.along[1][lane]) * tau + self.along[0][lane]
        };
        let [rx, ry, rz] = self.reference;
        if !self.rational {
            let x = rx + horner(0);
            let y = ry + horner(1);
            let z = rz + horner(2);
            let dx = slope(0);
            let dy = slope(1);
            let dz = slope(2);
            if !(x.is_finite()
                && y.is_finite()
                && z.is_finite()
                && dx.is_finite()
                && dy.is_finite()
                && dz.is_finite())
            {
                return None;
            }
            for (axis, (val, r)) in [(x, rx), (y, ry), (z, rz)].into_iter().enumerate() {
                if self.point_bound[axis] != 0.0
                    && 8.0 * f64::EPSILON * r.abs() + self.point_bound[axis]
                        > POWER_MAX_REL_ERR * val.abs()
                {
                    return None;
                }
            }
            for (axis, dval) in [dx, dy, dz].into_iter().enumerate() {
                if self.along_bound[axis] != 0.0
                    && self.along_bound[axis] > POWER_MAX_REL_ERR * dval.abs()
                {
                    return None;
                }
            }
            return Some((Point3::new(x, y, z), Vector3::new(dx, dy, dz)));
        }
        let weight = horner(3);
        if !(weight.is_normal() && weight >= 0.5 * self.min_weight) {
            return None;
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return None;
        }
        let ox = horner(0) * inv_w;
        let oy = horner(1) * inv_w;
        let oz = horner(2) * inv_w;
        let px = rx + ox;
        let py = ry + oy;
        let pz = rz + oz;
        let wd = slope(3);
        let dx = (slope(0) - ox * wd) * inv_w;
        let dy = (slope(1) - oy * wd) * inv_w;
        let dz = (slope(2) - oz * wd) * inv_w;
        if !(px.is_finite()
            && py.is_finite()
            && pz.is_finite()
            && dx.is_finite()
            && dy.is_finite()
            && dz.is_finite())
        {
            return None;
        }
        for (axis, ((val, off), ref_val)) in [((px, ox), rx), ((py, oy), ry), ((pz, oz), rz)]
            .into_iter()
            .enumerate()
        {
            if self.point_bound[axis] != 0.0 {
                let err = 8.0 * f64::EPSILON * ref_val.abs()
                    + (self.point_bound[axis] + off.abs() * self.point_bound[3]) * inv_w;
                if err > POWER_MAX_REL_ERR * val.abs() {
                    return None;
                }
            }
        }
        for (axis, (dval, off)) in [(dx, ox), (dy, oy), (dz, oz)].into_iter().enumerate() {
            if self.along_bound[axis] != 0.0 || self.along_bound[3] != 0.0 {
                let err = (self.along_bound[axis]
                    + off.abs() * self.along_bound[3]
                    + (self.point_bound[axis] * inv_w) * wd.abs())
                    * inv_w
                    + dval.abs() * (self.point_bound[3] * inv_w);
                if err > POWER_MAX_REL_ERR * dval.abs() {
                    return None;
                }
            }
        }
        Some((Point3::new(px, py, pz), Vector3::new(dx, dy, dz)))
    }
}

/// Bivariate power-basis cache for one knot span of a degree `1..=3` NURBS
/// surface patch (zero `fdiv` for polynomial, single `1/w` for rational, zero
/// `Vec<Vec<Pole>>` chasing across Newton iterations, zero FMA, exact
/// `WorkBudget` parity with `contract_surface_partials_fixed`).
#[derive(Clone, Copy)]
pub(crate) struct SurfacePatchPower {
    u_span: usize,
    v_span: usize,
    u_deg: usize,
    v_deg: usize,
    rational: bool,
    usable: bool,
    last_flags: u8,
    u_low: f64,
    u_high: f64,
    u_scale: f64,
    v_low: f64,
    v_high: f64,
    v_scale: f64,
    reference: [f64; 3],
    /// Power coefficients of `(p - reference) * w` (lanes 0..3) and `w` (lane 3),
    /// indexed as `coeffs[iu][iv][lane]`.
    coeffs: [[[f64; 4]; 4]; 4],
    coeff_bound: [f64; 4],
    min_weight: f64,
}

impl SurfacePatchPower {
    #[allow(clippy::too_many_arguments)]
    fn unusable(
        u_span: usize,
        v_span: usize,
        u_low: f64,
        u_high: f64,
        v_low: f64,
        v_high: f64,
        u_last: bool,
        v_last: bool,
    ) -> Self {
        Self {
            u_span,
            v_span,
            u_deg: 0,
            v_deg: 0,
            rational: false,
            usable: false,
            last_flags: u8::from(u_last) | (u8::from(v_last) << 1),
            u_low,
            u_high,
            u_scale: 0.0,
            v_low,
            v_high,
            v_scale: 0.0,
            reference: [0.0; 3],
            coeffs: [[[0.0; 4]; 4]; 4],
            coeff_bound: [0.0; 4],
            min_weight: 0.0,
        }
    }

    #[inline]
    fn contains(&self, u: f64, v: f64) -> bool {
        let u_last = (self.last_flags & 1) != 0;
        let v_last = (self.last_flags & 2) != 0;
        let in_u = u >= self.u_low && (u < self.u_high || (u_last && u == self.u_high));
        let in_v = v >= self.v_low && (v < self.v_high || (v_last && v == self.v_high));
        in_u && in_v
    }

    fn build(surface: &NurbsSurface, u_span: usize, v_span: usize) -> Option<Self> {
        let u_deg = usize::try_from(surface.u_degree()).ok()?;
        let v_deg = usize::try_from(surface.v_degree()).ok()?;
        if u_deg > 3 || v_deg > 3 {
            return None;
        }
        let u_knots = surface.u_knots().as_slice();
        let v_knots = surface.v_knots().as_slice();
        let u_count = surface.u_count();
        let v_count = surface.v_count();
        let u_basis = span_basis(u_knots, u_deg, u_span)?;
        let v_basis = span_basis(v_knots, v_deg, v_span)?;
        let u_low = *u_knots.get(u_span)?;
        let u_high = *u_knots.get(u_span + 1)?;
        let v_low = *v_knots.get(v_span)?;
        let v_high = *v_knots.get(v_span + 1)?;
        let u_scale = 1.0 / (u_high - u_low);
        let v_scale = 1.0 / (v_high - v_low);
        if !u_scale.is_finite() || !v_scale.is_finite() {
            return None;
        }
        let u_start = u_span.checked_sub(u_deg)?;
        let v_start = v_span.checked_sub(v_deg)?;
        let mut coeffs = [[[0.0_f64; 4]; 4]; 4];
        let mut min_weight = f64::INFINITY;
        let mut max_weight = 0.0_f64;
        let reference: [f64; 3];
        let rational: bool;
        match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                rational = false;
                let active_rows = rows.get(u_start..=u_span)?;
                let rp = active_rows.first()?.get(v_start)?.get();
                reference = [rp.x, rp.y, rp.z];
                let mut row_poly = [[[0.0_f64; 3]; 4]; 4];
                for (a, row) in active_rows.iter().enumerate() {
                    let cols = row.get(v_start..=v_span)?;
                    for (b, pole) in cols.iter().enumerate() {
                        let p = pole.get();
                        let dx = p.x - reference[0];
                        let dy = p.y - reference[1];
                        let dz = p.z - reference[2];
                        let vb = v_basis[b];
                        for (iv, &c) in vb.iter().enumerate().take(v_deg + 1) {
                            row_poly[a][iv][0] += c * dx;
                            row_poly[a][iv][1] += c * dy;
                            row_poly[a][iv][2] += c * dz;
                        }
                    }
                }
                for (a, ua) in u_basis.iter().enumerate().take(u_deg + 1) {
                    for (iu, &c) in ua.iter().enumerate().take(u_deg + 1) {
                        for iv in 0..=v_deg {
                            coeffs[iu][iv][0] += c * row_poly[a][iv][0];
                            coeffs[iu][iv][1] += c * row_poly[a][iv][1];
                            coeffs[iu][iv][2] += c * row_poly[a][iv][2];
                        }
                    }
                }
                min_weight = 1.0;
            }
            NurbsPoleGrid::Rational { rows } => {
                rational = true;
                let active_rows = rows.get(u_start..=u_span)?;
                let rp = active_rows.first()?.get(v_start)?.point.get();
                reference = [rp.x, rp.y, rp.z];
                let mut row_poly = [[[0.0_f64; 4]; 4]; 4];
                for (a, row) in active_rows.iter().enumerate() {
                    let cols = row.get(v_start..=v_span)?;
                    for (b, pole) in cols.iter().enumerate() {
                        let p = pole.point.get();
                        let w = pole.weight.get();
                        if !w.is_normal() || w <= 0.0 {
                            return None;
                        }
                        min_weight = min_weight.min(w);
                        max_weight = max_weight.max(w);
                        let sx = (p.x - reference[0]) * w;
                        let sy = (p.y - reference[1]) * w;
                        let sz = (p.z - reference[2]) * w;
                        let vb = v_basis[b];
                        for (iv, &c) in vb.iter().enumerate().take(v_deg + 1) {
                            row_poly[a][iv][0] += c * sx;
                            row_poly[a][iv][1] += c * sy;
                            row_poly[a][iv][2] += c * sz;
                            row_poly[a][iv][3] += c * w;
                        }
                    }
                }
                if max_weight > POWER_WEIGHT_RATIO_LIMIT * min_weight {
                    return None;
                }
                for (a, ua) in u_basis.iter().enumerate().take(u_deg + 1) {
                    for (iu, &c) in ua.iter().enumerate().take(u_deg + 1) {
                        for iv in 0..=v_deg {
                            for lane in 0..4 {
                                coeffs[iu][iv][lane] += c * row_poly[a][iv][lane];
                            }
                        }
                    }
                }
            }
        }
        let mut coeff_bound = [0.0_f64; 4];
        let mut finite = reference.iter().all(|v| v.is_finite());
        for coeff_row in coeffs.iter().take(u_deg + 1) {
            for cell in coeff_row.iter().take(v_deg + 1) {
                for (bound, &val) in coeff_bound.iter_mut().zip(cell) {
                    finite &= val.is_finite();
                    *bound += val.abs();
                }
            }
        }
        finite &= coeff_bound.iter().all(|v| v.is_finite());
        finite.then_some(Self {
            u_span,
            v_span,
            u_deg,
            v_deg,
            rational,
            usable: true,
            last_flags: u8::from(u_span + 1 == u_count) | (u8::from(v_span + 1 == v_count) << 1),
            u_low,
            u_high,
            u_scale,
            v_low,
            v_high,
            v_scale,
            reference,
            coeffs,
            coeff_bound,
            min_weight,
        })
    }

    #[inline]
    fn sample_partials(&self, u: f64, v: f64, placement: Placement) -> Option<Partials> {
        const GUARD_MULT: f64 = 64.0 * (f64::EPSILON * 0.5) / POWER_MAX_REL_ERR;
        let tu = (u - self.u_low) * self.u_scale;
        let tv = (v - self.v_low) * self.v_scale;
        if !(0.0..=1.0).contains(&tu) || !(0.0..=1.0).contains(&tv) {
            return None;
        }
        let nu = self.u_deg;
        let nv = self.v_deg;
        let lane_limit = if self.rational { 4 } else { 3 };
        let mut p_row = [[0.0_f64; 4]; 4];
        let mut dv_row = [[0.0_f64; 4]; 4];
        for iu in 0..=nu {
            let row = &self.coeffs[iu];
            for lane in 0..lane_limit {
                let mut val = row[nv][lane];
                let mut der = 0.0_f64;
                for iv in (0..nv).rev() {
                    der = der * tv + val;
                    val = val * tv + row[iv][lane];
                }
                p_row[iu][lane] = val;
                dv_row[iu][lane] = der;
            }
        }
        let mut p_hom = [0.0_f64; 4];
        let mut du_hom = [0.0_f64; 4];
        let mut dv_hom = [0.0_f64; 4];
        for lane in 0..lane_limit {
            let mut val = p_row[nu][lane];
            let mut der_u = 0.0_f64;
            let mut val_dv = dv_row[nu][lane];
            for iu in (0..nu).rev() {
                der_u = der_u * tu + val;
                val = val * tu + p_row[iu][lane];
                val_dv = val_dv * tu + dv_row[iu][lane];
            }
            p_hom[lane] = val;
            du_hom[lane] = der_u * self.u_scale;
            dv_hom[lane] = val_dv * self.v_scale;
        }
        let max_coord_bound = self.coeff_bound[0]
            .max(self.coeff_bound[1])
            .max(self.coeff_bound[2]);
        let (pt_local, du_local, dv_local) = if self.rational {
            let w = p_hom[3];
            if !w.is_normal() || w < 0.5 * self.min_weight {
                return None;
            }
            let inv_w = 1.0 / w;
            let ox = p_hom[0] * inv_w;
            let oy = p_hom[1] * inv_w;
            let oz = p_hom[2] * inv_w;
            let pt = [
                self.reference[0] + ox,
                self.reference[1] + oy,
                self.reference[2] + oz,
            ];
            let du = [
                (du_hom[0] - ox * du_hom[3]) * inv_w,
                (du_hom[1] - oy * du_hom[3]) * inv_w,
                (du_hom[2] - oz * du_hom[3]) * inv_w,
            ];
            let dv = [
                (dv_hom[0] - ox * dv_hom[3]) * inv_w,
                (dv_hom[1] - oy * dv_hom[3]) * inv_w,
                (dv_hom[2] - oz * dv_hom[3]) * inv_w,
            ];
            let o_max = ox.abs().max(oy.abs()).max(oz.abs());
            let hom_scale = (max_coord_bound + o_max * self.coeff_bound[3]) * inv_w;
            let p_max = pt[0].abs().max(pt[1].abs()).max(pt[2].abs());
            let du_max = du[0].abs().max(du[1].abs()).max(du[2].abs());
            let dv_max = dv[0].abs().max(dv[1].abs()).max(dv[2].abs());
            if p_max < GUARD_MULT * hom_scale
                || du_max < GUARD_MULT * hom_scale * self.u_scale
                || dv_max < GUARD_MULT * hom_scale * self.v_scale
            {
                return None;
            }
            (pt, du, dv)
        } else {
            let pt = [
                self.reference[0] + p_hom[0],
                self.reference[1] + p_hom[1],
                self.reference[2] + p_hom[2],
            ];
            let p_max = pt[0].abs().max(pt[1].abs()).max(pt[2].abs());
            let du_max = du_hom[0].abs().max(du_hom[1].abs()).max(du_hom[2].abs());
            let dv_max = dv_hom[0].abs().max(dv_hom[1].abs()).max(dv_hom[2].abs());
            if p_max < GUARD_MULT * max_coord_bound
                || du_max < GUARD_MULT * max_coord_bound * self.u_scale
                || dv_max < GUARD_MULT * max_coord_bound * self.v_scale
            {
                return None;
            }
            (
                pt,
                [du_hom[0], du_hom[1], du_hom[2]],
                [dv_hom[0], dv_hom[1], dv_hom[2]],
            )
        };
        let point = Point3::new(pt_local[0], pt_local[1], pt_local[2]);
        let du = Vector3::new(du_local[0], du_local[1], du_local[2]);
        let dv = Vector3::new(dv_local[0], dv_local[1], dv_local[2]);
        if !(point.is_finite() && du.is_finite() && dv.is_finite()) {
            return None;
        }
        Some(Partials {
            point: placement.point(point),
            du: placement.vector(du),
            dv: placement.vector(dv),
        })
    }

    #[inline]
    fn partials_work(&self) -> usize {
        let nu = self.u_deg + 1;
        let nv = self.v_deg + 1;
        nu * nv + nu * (nu + 1) + nv * (nv + 1)
    }
}

/// Evaluate NURBS surface first partials using a reusable bivariate
/// [`SurfacePatchPower`] cache across sequential Newton steps on the same
/// knot span, falling back to `nurbs_surface_partials_fast_in_domain_with_hint_inner`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn nurbs_surface_partials_fast_with_patch(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    domain: [[f64; 2]; 2],
    placement: Placement,
    span_hint: &mut Option<(usize, usize)>,
    patch_cache: &mut Option<SurfacePatchPower>,
) -> Measure<Option<Partials>> {
    if let (Some(u_in), Some(v_in)) = (in_domain(u, domain[0]), in_domain(v, domain[1])) {
        if let Some(patch) = patch_cache.as_ref() {
            if patch.contains(u_in, v_in) {
                *span_hint = Some((patch.u_span, patch.v_span));
                if patch.usable {
                    if let Some(partials) = patch.sample_partials(u_in, v_in, placement) {
                        eval.charge(patch.partials_work())?;
                        return Ok(Some(partials));
                    }
                }
            }
        }
        let u_deg = usize::try_from(surface.u_degree()).ok();
        let v_deg = usize::try_from(surface.v_degree()).ok();
        if let (Some(pu), Some(pv)) = (u_deg, v_deg) {
            if pu <= 3 && pv <= 3 {
                let u_knots = surface.u_knots().as_slice();
                let v_knots = surface.v_knots().as_slice();
                let (mut uh, mut vh) = match *span_hint {
                    Some((a, b)) => (Some(a), Some(b)),
                    None => (None, None),
                };
                if let (Some(us), Some(vs)) = (
                    span_with_hint(u_knots, pu, surface.u_count(), u_in, &mut uh),
                    span_with_hint(v_knots, pv, surface.v_count(), v_in, &mut vh),
                ) {
                    *span_hint = Some((us, vs));
                    let need_build = patch_cache
                        .as_ref()
                        .is_none_or(|p| p.u_span != us || p.v_span != vs);
                    if need_build {
                        let built =
                            SurfacePatchPower::build(surface, us, vs).unwrap_or_else(|| {
                                SurfacePatchPower::unusable(
                                    us,
                                    vs,
                                    u_knots.get(us).copied().unwrap_or(0.0),
                                    u_knots.get(us + 1).copied().unwrap_or(0.0),
                                    v_knots.get(vs).copied().unwrap_or(0.0),
                                    v_knots.get(vs + 1).copied().unwrap_or(0.0),
                                    us + 1 == surface.u_count(),
                                    vs + 1 == surface.v_count(),
                                )
                            });
                        *patch_cache = Some(built);
                    }
                    if let Some(patch) = patch_cache.as_ref().filter(|p| p.usable) {
                        if let Some(partials) = patch.sample_partials(u_in, v_in, placement) {
                            eval.charge(patch.partials_work())?;
                            return Ok(Some(partials));
                        }
                    }
                }
            }
        }
    }
    nurbs_surface_partials_fast_in_domain_with_hint_inner(
        eval,
        surface,
        [u, v],
        domain,
        placement,
        span_hint,
        true,
    )
}

/// Stack-local variant of [`nurbs_curve_point_and_tangent_cached`] avoiding
/// mutex locking. When `charge_count == 2`, charges twice the fast-path work
/// units (falling back uncharged when remaining budget is smaller) to preserve
/// exact `WorkBudget` parity with separate `point()` and `tangent()` calls.
pub(crate) fn nurbs_curve_point_and_tangent_local_cached(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    t: f64,
    placement: Placement,
    cache: &mut Option<CurveSpanPower>,
    charge_count: usize,
) -> Measure<Option<(Point3, Vector3)>> {
    if let Ok(degree) = usize::try_from(curve.degree()) {
        if (1..=3).contains(&degree) {
            let knots = curve.knots();
            let count = curve.pole_count();
            if let (Some(low), Some(high)) = (knots.get(degree).copied(), knots.get(count).copied())
            {
                let t_eval = if curve.periodic() && !(low..=high).contains(&t) {
                    low + (t - low).rem_euclid(high - low)
                } else {
                    t
                };
                if (low..=high).contains(&t_eval) {
                    if cache.as_ref().is_none_or(|p| !p.contains(t_eval)) {
                        if let Some(span_idx) = span(knots, degree, count, t_eval) {
                            if cache.as_ref().is_none_or(|p| p.span != span_idx) {
                                let built =
                                    CurveSpanPower::of(curve, span_idx).unwrap_or_else(|| {
                                        let s_low = knots.get(span_idx).copied().unwrap_or(0.0);
                                        let s_high =
                                            knots.get(span_idx + 1).copied().unwrap_or(0.0);
                                        CurveSpanPower::unusable(
                                            span_idx,
                                            s_low,
                                            s_high,
                                            span_idx + 1 == count,
                                        )
                                    });
                                *cache = Some(built);
                            }
                        }
                    }
                    if let Some(power) = cache.as_ref().filter(|p| p.usable) {
                        if let Some((at, tangent)) = power.sample_local(t_eval) {
                            let work = ((power.degree + 1) * (power.degree + 2))
                                .saturating_mul(charge_count);
                            if eval.work.remaining() < work {
                                return Ok(None);
                            }
                            eval.charge(work)?;
                            return Ok(Some((placement.point(at), placement.vector(tangent))));
                        }
                    }
                }
            }
        }
    }
    Ok(None)
}

/// Fast binary64 point and first derivative for a NURBS curve using a cached
/// [`CurveSpanPower`] for degree `1..=3`, falling back to
/// [`nurbs_curve_point_and_tangent_fast`] when unavailable or guarded out.
pub(crate) fn nurbs_curve_point_and_tangent_cached(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    t: f64,
    placement: Placement,
    cache: Option<&std::sync::Mutex<Option<CurveSpanPower>>>,
) -> Measure<Option<(Point3, Vector3)>> {
    if let Some(cache) = cache {
        if let Ok(degree) = usize::try_from(curve.degree()) {
            if (1..=3).contains(&degree) {
                let knots = curve.knots();
                let count = curve.pole_count();
                if let (Some(low), Some(high)) =
                    (knots.get(degree).copied(), knots.get(count).copied())
                {
                    let t_eval = if curve.periodic() && !(low..=high).contains(&t) {
                        low + (t - low).rem_euclid(high - low)
                    } else {
                        t
                    };
                    if (low..=high).contains(&t_eval) {
                        let mut guard = cache
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        if guard.as_ref().is_none_or(|p| !p.contains(t_eval)) {
                            if let Some(span_idx) = span(knots, degree, count, t_eval) {
                                if guard.as_ref().is_none_or(|p| p.span != span_idx) {
                                    let built =
                                        CurveSpanPower::of(curve, span_idx).unwrap_or_else(|| {
                                            let s_low = knots.get(span_idx).copied().unwrap_or(0.0);
                                            let s_high =
                                                knots.get(span_idx + 1).copied().unwrap_or(0.0);
                                            CurveSpanPower::unusable(
                                                span_idx,
                                                s_low,
                                                s_high,
                                                span_idx + 1 == count,
                                            )
                                        });
                                    *guard = Some(built);
                                }
                            }
                        }
                        if let Some(power) = guard.as_ref().filter(|p| p.usable) {
                            if let Some((at, tangent)) = power.sample_local(t_eval) {
                                let work = (power.degree + 1) * (power.degree + 2);
                                drop(guard);
                                eval.charge(work)?;
                                return Ok(Some((placement.point(at), placement.vector(tangent))));
                            }
                        }
                    }
                }
            }
        }
    }
    nurbs_curve_point_and_tangent_fast(eval, curve, t, placement)
}

/// Evaluate curve speeds `|C'(t)|` across `K` ordered nodes inside one knot
/// span with a single cache lock, `SoA` Horner loop, and `WorkBudget` charge.
pub(crate) fn nurbs_curve_speeds_batch_cached<const K: usize>(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    xs: &[f64; K],
    placement: Placement,
    cache: Option<&std::sync::Mutex<Option<CurveSpanPower>>>,
) -> Measure<Option<[f64; K]>> {
    let Some(cache) = cache else {
        return Ok(None);
    };
    if K == 0 {
        return Ok(None);
    }
    let Ok(degree) = usize::try_from(curve.degree()) else {
        return Ok(None);
    };
    if !(1..=3).contains(&degree) {
        return Ok(None);
    }
    let knots = curve.knots();
    let count = curve.pole_count();
    let (Some(low), Some(high)) = (knots.get(degree).copied(), knots.get(count).copied()) else {
        return Ok(None);
    };
    if xs[0] < low || xs[K - 1] > high {
        return Ok(None);
    }
    let Some(span_idx) = span(knots, degree, count, xs[0]) else {
        return Ok(None);
    };
    let Some(span_high) = knots.get(span_idx + 1).copied() else {
        return Ok(None);
    };
    if !(xs[K - 1] < span_high
        || (xs[0] == xs[K - 1] && span(knots, degree, count, xs[K - 1]) == Some(span_idx)))
    {
        return Ok(None);
    }
    let batch_work = K * (degree + 1) * (degree + 2);
    if eval.work.remaining() < batch_work {
        return Ok(None);
    }
    let mut guard = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.as_ref().is_none_or(|p| p.span != span_idx) {
        let built = CurveSpanPower::of(curve, span_idx).unwrap_or_else(|| {
            let s_low = knots.get(span_idx).copied().unwrap_or(0.0);
            CurveSpanPower::unusable(span_idx, s_low, span_high, span_idx + 1 == count)
        });
        *guard = Some(built);
    }
    let Some(power) = guard.as_ref().filter(|p| p.usable) else {
        return Ok(None);
    };
    let Some(speeds) = power.sample_speeds_batch(xs, placement) else {
        return Ok(None);
    };
    drop(guard);
    eval.charge(batch_work)?;
    Ok(Some(speeds))
}

/// Find the knot span index of `t` inside a curve's knot vector.
pub(crate) fn curve_knot_span(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<usize> {
    span(knots, degree, count, t)
}

/// The nonzero basis values of `degree` at `t` in `span` and their first
/// derivatives; `false` where one is not finite.
fn basis(
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    match degree {
        1 => basis_degree_1(knots, span, t, values, slopes),
        2 => basis_order::<3, 2>(knots, span, t, values, slopes),
        3 => basis_order::<4, 3>(knots, span, t, values, slopes),
        4 => basis_order::<5, 4>(knots, span, t, values, slopes),
        5 => basis_order::<6, 5>(knots, span, t, values, slopes),
        _ => basis_sized::<{ MAX_COLUMN_DEGREE + 1 }>(knots, degree, span, t, values, slopes),
    }
}

#[inline]
fn eval_basis_fixed<const N: usize, const P: usize>(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    if P == 1 {
        basis_degree_1(knots, span, t, values, slopes)
    } else {
        basis_order::<N, P>(knots, span, t, values, slopes)
    }
}

#[inline]
fn basis_degree_1(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    let left1 = t - knots[span];
    let right1 = knots[span + 1] - t;
    let denom = right1 + left1;
    let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
    values[0] = right1 * ratio;
    values[1] = left1 * ratio;
    slopes[0] = -ratio;
    slopes[1] = ratio;
    values[0].is_finite() && values[1].is_finite() && slopes[0].is_finite() && slopes[1].is_finite()
}

fn basis_order<const N: usize, const P: usize>(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    const {
        assert!(P >= 1 && P <= 5);
        assert!(N == P + 1);
    }
    let p_f64 = const { [0.0, 1.0, 2.0, 3.0, 4.0, 5.0][P] };
    let k = &knots[span + 1 - P..=span + P];
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut last_ratios = [0.0; N];
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..P {
        left[j] = t - k[P - j];
        right[j] = k[P - 1 + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            let ratio = if denominator == 0.0 {
                0.0
            } else {
                row[r] / denominator
            };
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    left[P] = t - k[0];
    right[P] = k[2 * P - 1] - t;
    let mut saved = 0.0;
    for r in 0..P {
        let denominator = right[r + 1] + left[P - r];
        let ratio = if denominator == 0.0 {
            0.0
        } else {
            row[r] / denominator
        };
        last_ratios[r] = ratio;
        row[r] = saved + right[r + 1] * ratio;
        saved = left[P - r] * ratio;
    }
    row[P] = saved;
    let values = &mut values[..=P];
    let slopes = &mut slopes[..=P];
    for r in 0..=P {
        values[r] = row[r];
        let rising = if r >= 1 { last_ratios[r - 1] } else { 0.0 };
        let falling = if r < P { last_ratios[r] } else { 0.0 };
        slopes[r] = p_f64 * (rising - falling);
        if !(values[r].is_finite() && slopes[r].is_finite()) {
            return false;
        }
    }
    true
}

fn basis_sized<const N: usize>(
    knots: &[f64],
    p: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut last_ratios = [0.0; N];
    // Each entry of the previous degree has one reader. Replace it in place.
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..=p {
        left[j] = t - knots[span + 1 - j];
        right[j] = knots[span + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            let ratio = if denominator == 0.0 {
                0.0
            } else {
                row[r] / denominator
            };
            if j == p {
                last_ratios[r] = ratio;
            }
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    let Some(scale) = f64_from_index(p) else {
        return false;
    };
    for r in 0..=p {
        values[r] = row[r];
        slopes[r] = if p == 0 {
            0.0
        } else {
            let rising = if r >= 1 { last_ratios[r - 1] } else { 0.0 };
            let falling = if r < p { last_ratios[r] } else { 0.0 };
            scale * (rising - falling)
        };
        if !(values[r].is_finite() && slopes[r].is_finite()) {
            return false;
        }
    }
    true
}

#[inline]
fn eval_basis_values_fixed<const N: usize, const P: usize>(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
) -> bool {
    if P == 1 {
        basis_values_degree_1(knots, span, t, values)
    } else {
        basis_values_order::<N, P>(knots, span, t, values)
    }
}

#[inline]
fn basis_values_degree_1(knots: &[f64], span: usize, t: f64, values: &mut [f64]) -> bool {
    let left1 = t - knots[span];
    let right1 = knots[span + 1] - t;
    let denom = right1 + left1;
    let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
    values[0] = right1 * ratio;
    values[1] = left1 * ratio;
    values[0].is_finite() && values[1].is_finite()
}

fn basis_values_only(
    knots: &[f64],
    degree: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
) -> bool {
    match degree {
        0 => {
            values[0] = 1.0;
            true
        }
        1 => basis_values_degree_1(knots, span, t, values),
        2 => basis_values_order::<3, 2>(knots, span, t, values),
        3 => basis_values_order::<4, 3>(knots, span, t, values),
        4 => basis_values_order::<5, 4>(knots, span, t, values),
        5 => basis_values_order::<6, 5>(knots, span, t, values),
        _ => basis_values_sized::<{ MAX_COLUMN_DEGREE + 1 }>(knots, degree, span, t, values),
    }
}

fn basis_values_order<const N: usize, const P: usize>(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
) -> bool {
    const {
        assert!(P >= 1 && P <= 5);
        assert!(N == P + 1);
    }
    let k = &knots[span + 1 - P..=span + P];
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..=P {
        left[j] = t - k[P - j];
        right[j] = k[P - 1 + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            let ratio = if denominator == 0.0 {
                0.0
            } else {
                row[r] / denominator
            };
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    let values = &mut values[..=P];
    for r in 0..=P {
        values[r] = row[r];
        if !values[r].is_finite() {
            return false;
        }
    }
    true
}

fn basis_values_sized<const N: usize>(
    knots: &[f64],
    p: usize,
    span: usize,
    t: f64,
    values: &mut [f64],
) -> bool {
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..=p {
        left[j] = t - knots[span + 1 - j];
        right[j] = knots[span + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            let ratio = if denominator == 0.0 {
                0.0
            } else {
                row[r] / denominator
            };
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    for r in 0..=p {
        values[r] = row[r];
        if !values[r].is_finite() {
            return false;
        }
    }
    true
}

fn second_basis(knots: &[f64], degree: usize, span: usize, t: f64, second: &mut Basis) -> bool {
    if degree < 2 {
        second[..=degree].fill(0.0);
        return true;
    }
    let mut lower = [0.0; MAX_COLUMN_DEGREE + 1];
    let mut slopes = [0.0; MAX_COLUMN_DEGREE + 1];
    if !basis(knots, degree - 1, span, t, &mut lower, &mut slopes) {
        return false;
    }
    let Some(scale) = f64_from_index(degree) else {
        return false;
    };
    let quotient = |value, a: f64, b| if a == b { 0.0 } else { value / (a - b) };
    for (r, entry) in second.iter_mut().enumerate().take(degree + 1) {
        let i = span + r - degree;
        let rising = if r > 0 {
            quotient(slopes[r - 1], knots[i + degree], knots[i])
        } else {
            0.0
        };
        let falling = if r < degree {
            quotient(slopes[r], knots[i + degree + 1], knots[i + 1])
        } else {
            0.0
        };
        *entry = scale * (rising - falling);
        if !entry.is_finite() {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::topology::{BodyKind, Sense};

    use super::Column;
    use crate::budget::{PassAllowance, WorkProfile};
    use crate::canonical::placement::Placement;
    use crate::canonical::surface::{Chart, NurbsChart};
    use crate::context::Eval;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::math::{Point3, Vector3};
    /// The placed point and partials along and across an isoline at `s` in
    /// `span`, formed from the basis values at `s` as a sample without a
    /// power form forms them.
    fn by_basis(isoline: &super::Isoline<'_>, span: usize, s: f64) -> [[f64; 3]; 3] {
        let super::Isoline {
            knots,
            degree,
            controls,
            across,
            placement,
            ..
        } = isoline;
        let degree = *degree;
        let rational = isoline.kind == super::ControlKind::Rational;
        let mut values = [0.0; 4];
        let mut slopes = [0.0; 4];
        assert!(super::basis(
            knots,
            degree,
            span,
            s,
            &mut values,
            &mut slopes
        ));
        let mut point = [0.0; 4];
        let mut along = [0.0; 4];
        let mut partial = [0.0; 4];
        for r in 0..=degree {
            let (control, across) = (controls[span - degree + r], across[span - degree + r]);
            for lane in 0..4 {
                point[lane] += values[r] * control[lane];
                along[lane] += slopes[r] * control[lane];
                partial[lane] += values[r] * across[lane];
            }
        }
        let weight = if rational { point[3] } else { 1.0 };
        let at = [0, 1, 2].map(|lane| point[lane] / weight);
        let derivative = |lanes: [f64; 4]| {
            let weight_slope = if rational { lanes[3] } else { 0.0 };
            Vector3::new(
                (lanes[0] - at[0] * weight_slope) / weight,
                (lanes[1] - at[1] * weight_slope) / weight,
                (lanes[2] - at[2] * weight_slope) / weight,
            )
        };
        let point = placement.point(Point3::new(at[0], at[1], at[2]));
        let along = placement.vector(derivative(along));
        let across = placement.vector(derivative(partial));
        [
            [point.x, point.y, point.z],
            [along.x, along.y, along.z],
            [across.x, across.y, across.z],
        ]
    }

    #[test]
    fn span_power_form_matches_the_basis_evaluation() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut unit = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            f64::from(u32::try_from(state >> 40).unwrap()) / 16_777_216.0
        };
        let rotation = cadmpeg_ir::transform::Transform::affine([
            [0.6, -0.8, 0.0, 120.0],
            [0.8, 0.6, 0.0, -35.0],
            [0.0, 0.0, 1.0, 7.5],
        ])
        .unwrap();
        // The largest difference relative to the vector, near the origin and
        // far from it, where the basis evaluation keeps a rounding error of
        // the distance in its partials.
        let mut largest = [0.0_f64; 2];
        let mut checked = 0;
        for case in 0..3000 {
            let degree = 1 + case % 3;
            let count = degree + 1 + case % 5;
            let mut knots = vec![0.0; degree + 1];
            let mut at = 0.0;
            while knots.len() < count {
                at += 0.05 + unit();
                knots.push(at);
                if unit() < 0.2 && knots.len() < count {
                    knots.push(at);
                }
            }
            at += 0.05 + unit();
            knots.extend(std::iter::repeat_n(at, degree + 1));
            let rational = case % 2 == 1;
            let offset = if case % 7 == 0 { 500.0 } else { 0.0 };
            let mut controls = super::Controls::new(count);
            let mut across = super::Controls::new(count);
            for _ in 0..count {
                let weight = if rational { 0.3 + 2.0 * unit() } else { 1.0 };
                let mut lanes = [0.0, 0.0, 0.0, weight];
                for lane in &mut lanes[..3] {
                    *lane = (offset + 4.0 * unit() - 2.0) * weight;
                }
                controls.push(lanes);
                let weight = if rational { unit() - 0.5 } else { 0.0 };
                across.push([unit() - 0.5, unit() - 0.5, unit() - 0.5, weight]);
            }
            let placement = if case % 3 == 0 {
                Placement::identity()
            } else {
                Placement::of(rotation).unwrap()
            };
            let isoline = super::Isoline {
                knots: &knots,
                degree,
                domain: [0.0, at],
                kind: super::ControlKind::new(rational, degree, &controls),
                pole_offset: 0,
                pole_count: controls.len(),
                controls,
                across,
                along_u: true,
                twice_across: None,
                offset_distance: None,
                periodic: false,
                placement,
                last_span: std::cell::Cell::new(None),
                span_power: std::cell::RefCell::new(None),
                span_bases: None,
            };
            for span in degree..count {
                if knots[span] == knots[span + 1] {
                    continue;
                }
                let power = super::SpanPower::of(&isoline, span).unwrap();
                for step in 0..=8 {
                    let s = knots[span] + (knots[span + 1] - knots[span]) * f64::from(step) / 8.0;
                    let s = s.min(knots[span + 1]);
                    let (point, along, partial) = power.sample(s, rational, true).unwrap();
                    let expected = by_basis(&isoline, span, s);
                    for (found, expected) in [
                        [point.x, point.y, point.z],
                        [along.x, along.y, along.z],
                        [partial.x, partial.y, partial.z],
                    ]
                    .iter()
                    .zip(expected)
                    {
                        let norm = expected
                            .iter()
                            .fold(0.0_f64, |norm, value| norm.max(value.abs()));
                        for (found, expected) in found.iter().zip(expected) {
                            let difference = (found - expected).abs() / norm.max(1.0e-300);
                            largest[usize::from(offset != 0.0)] =
                                largest[usize::from(offset != 0.0)].max(difference);
                        }
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 10_000, "{checked}");
        assert!(largest[0] < 1.0e-13, "{largest:?}");
        assert!(largest[1] < 1.0e-11, "{largest:?}");
    }

    #[test]
    fn bezier_basis_values_and_slopes() {
        let mut values = [0.0; 4];
        let mut slopes = [0.0; 4];
        assert!(super::basis(
            &[0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            2,
            2,
            0.25,
            &mut values,
            &mut slopes,
        ));
        assert_eq!(&values[..3], &[0.5625, 0.375, 0.0625]);
        assert_eq!(&slopes[..3], &[-1.5, 1.0, 0.5]);

        assert!(super::basis(
            &[0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            3,
            3,
            0.5,
            &mut values,
            &mut slopes,
        ));
        assert_eq!(values, [0.125, 0.375, 0.375, 0.125]);
        assert_eq!(slopes, [-0.75, -0.75, 0.75, 0.75]);

        assert!(super::basis(
            &[0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0],
            2,
            4,
            0.5,
            &mut values,
            &mut slopes,
        ));
        assert_eq!(&values[..3], &[1.0, 0.0, 0.0]);
        assert_eq!(&slopes[..3], &[-4.0, 4.0, 0.0]);
    }

    #[test]
    fn clamped_midpoint_matches_bernstein_coefficients() {
        for degree in 0..=super::MAX_COLUMN_DEGREE {
            let mut knots = vec![0.0; degree + 1];
            knots.resize(2 * (degree + 1), 1.0);
            let mut values = [0.0; super::MAX_COLUMN_DEGREE + 1];
            let mut slopes = values;
            assert!(super::basis(
                &knots,
                degree,
                degree,
                0.5,
                &mut values,
                &mut slopes,
            ));
            let p = super::f64_from_index(degree).unwrap();
            let mut value = 1.0 / super::f64_from_index(1 << degree).unwrap();
            for r in 0..=degree {
                let i = super::f64_from_index(r).unwrap();
                assert_eq!(values[r], value);
                assert_eq!(slopes[r], 2.0 * (2.0 * i - p) * value);
                value = value * (p - i) / (i + 1.0);
            }
        }
    }

    /// A rational patch of degree two by three with an interior knot in each
    /// direction, sampled at its domain ends, its knots and between them.
    #[test]
    fn a_column_matches_the_chart_along_its_isoline() {
        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..5)
                    .map(|j| {
                        let (x, y) = (f64::from(i), f64::from(j));
                        let z = (x * 0.7 + y * 1.3).sin();
                        ([x, y, z], 1.0 + 0.25 * f64::from((i + j) % 3))
                    })
                    .collect()
            })
            .collect();
        let patch = builder.nurbs(
            (2, vec![0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.6, 1.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("a NURBS surface");
        };
        let base = NurbsChart::new(surface, Placement::identity()).unwrap();
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        for distance in [None, Some(-0.125), Some(0.125)] {
            let mut chart = base;
            chart.column_offset = distance;
            let chart = Chart::Nurbs(chart);
            for u in [0.0, 0.17, 0.4, 0.83, 1.0] {
                let column = Column::new(&eval, &chart, u).unwrap();
                assert!(column.isoline.is_some());
                for s in [0.0, 0.31, 0.6, 0.94, 0.9, 0.6, 0.59, 0.31, 1.0] {
                    let before = slice.remaining();
                    let fast = column.partials(&eval, s).unwrap();
                    let used = before - slice.remaining();
                    column.isoline.as_ref().unwrap().last_span.set(None);
                    let before = slice.remaining();
                    let fresh = column.partials(&eval, s).unwrap();
                    assert_eq!(used, before - slice.remaining());
                    for (a, b) in [
                        (fast.point.x, fresh.point.x),
                        (fast.point.y, fresh.point.y),
                        (fast.point.z, fresh.point.z),
                        (fast.du.x, fresh.du.x),
                        (fast.du.y, fresh.du.y),
                        (fast.du.z, fresh.du.z),
                        (fast.dv.x, fresh.dv.x),
                        (fast.dv.y, fresh.dv.y),
                        (fast.dv.z, fresh.dv.z),
                    ] {
                        assert_eq!(a.to_bits(), b.to_bits(), "{u} {s}");
                    }
                    let normal = column.normal(&eval, s).unwrap();
                    let expected_normal = fast.du.cross(fast.dv);
                    assert_eq!(normal.x.to_bits(), expected_normal.x.to_bits());
                    assert_eq!(normal.y.to_bits(), expected_normal.y.to_bits());
                    assert_eq!(normal.z.to_bits(), expected_normal.z.to_bits());
                    let exact = match distance {
                        None => chart.partials(&eval, u, s).unwrap(),
                        Some(distance) => {
                            let support = cadmpeg_ir::eval::nurbs_surface_second_partials(
                                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                                surface,
                                u,
                                s,
                            )
                            .unwrap();
                            let offset =
                                cadmpeg_ir::eval::offset_surface_partials(support, distance)
                                    .unwrap();
                            super::Partials {
                                point: offset.point.get(),
                                du: offset.du.get(),
                                dv: offset.dv.get(),
                            }
                        }
                    };
                    assert!(fast.point.distance(exact.point) < 1.0e-13, "{u} {s}");
                    assert!((fast.du - exact.du).norm() < 1.0e-12, "{u} {s}");
                    assert!((fast.dv - exact.dv).norm() < 1.0e-12, "{u} {s}");
                }
            }
        }
    }

    #[test]
    fn perpendicular_turn_and_short_intervals_keep_their_area() {
        use super::{mean_length, Portable, Vector3};
        let a = Vector3::new(1.0, 0.0, 0.0);
        for turn in [0.125, 1.0e-8, 1.0e-15] {
            let b = Vector3::new(1.0, turn, 0.0);
            let expected = 0.5 * (b.norm() + turn.portable_asinh() / turn);
            for (p, q) in [(a, b), (b, a)] {
                assert!((mean_length(p, q).unwrap() - expected).abs() <= 4.0 * f64::EPSILON);
            }
        }
        assert_eq!(mean_length(a, a), Some(1.0));
        assert!(mean_length(a, a.scale(-1.0)).is_none());
        assert!(mean_length(a, a.scale(0.0)).is_none());
        assert!(mean_length(a.scale(0.0), a.scale(0.0)).is_none());
    }

    #[test]
    fn affine_errors_cover_trimmed_spans_and_signed_flux_in_both_directions() {
        use super::{AffineColumn, ControlKind, Isoline, Point3, Portable};
        // S(t, u) = (t, u, t u/8 + 3) at u = 0, with a repeated knot.
        let mut controls = super::Controls::new(4);
        let mut across = super::Controls::new(4);
        for t in [0.0, 0.5, 0.5, 1.0] {
            controls.push([t, 0.0, 3.0, 1.0]);
            across.push([0.0, 1.0, t / 8.0, 0.0]);
        }
        let mut iso = Isoline {
            knots: &[0.0, 0.0, 0.5, 0.5, 1.0, 1.0],
            degree: 1,
            domain: [0.25, 1.0],
            pole_offset: 0,
            pole_count: controls.len(),
            controls,
            across,
            along_u: true,
            kind: ControlKind::PolynomialBounded,
            twice_across: None,
            offset_distance: None,
            periodic: false,
            placement: Placement::identity(),
            last_span: std::cell::Cell::new(None),
            span_power: std::cell::RefCell::new(None),
            span_bases: None,
        };
        let primitive =
            |t: f64| 0.5 * (t * (1.0 + t * t / 64.0).sqrt() + 8.0 * (t / 8.0).portable_asinh());
        for along_u in [true, false] {
            iso.along_u = along_u;
            let column = AffineColumn { isoline: &iso };
            for (a, b) in [(0.25, 1.0), (1.0, 0.25), (0.5, 0.75)] {
                let (area, error) = column.area(a, b).unwrap();
                assert!((area - (primitive(b) - primitive(a))).abs() <= error);
                assert!(error <= 1.0e-12 * area.abs());
                let (flux, error) = column
                    .orientation(a, b, Point3::new(0.0, 0.0, 0.0))
                    .unwrap();
                let width = if along_u { b - a } else { a - b };
                for (k, expected) in [width, 0.0, -width * (a + b) / 16.0, width]
                    .into_iter()
                    .enumerate()
                {
                    assert!((flux[k] - expected).abs() <= error[k]);
                }
            }
            assert!(column
                .orientation(0.0, 1.0, Point3::new(0.0, 0.0, 0.0))
                .is_none());
        }
        iso.across.inline[3][3] = 1.0;
        assert!(AffineColumn { isoline: &iso }.area(0.25, 1.0).is_none());
    }

    /// The placed partials of a degree-one affine isoline follow the
    /// chart's own, and its closed forms of the area density and of a
    /// polynomial density follow a fine quadrature of them, whether the
    /// density barely turns along the isoline or turns a lot.
    #[test]
    fn an_affine_isoline_integrates_in_closed_form() {
        for weights_vary in [false, true] {
            for ruling_varies in [false, true] {
                let mut builder = Builder::new();
                let rows: Vec<Vec<([f64; 3], f64)>> = (0..3)
                    .map(|i| {
                        (0..2)
                            .map(|j| {
                                let (i, j) = (f64::from(i), f64::from(j));
                                let spread = if ruling_varies { i * i } else { 1.0 };
                                let point = [
                                    1.7 * i + 0.4 * i * i + (0.3 + 0.5 * spread) * j,
                                    0.6 * i - (1.2 + 0.7 * spread) * j,
                                    (0.9 * i).sin() + (0.8 + 0.3 * spread) * j,
                                ];
                                let weight = if weights_vary {
                                    1.0 + 0.25 * j
                                } else {
                                    1.0 + 0.5 * i
                                };
                                (point, weight)
                            })
                            .collect()
                    })
                    .collect();
                let patch = builder.nurbs(
                    (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
                    (1, vec![0.0, 0.0, 1.0, 1.0]),
                    &rows,
                );
                builder.face(&patch, Sense::Forward, &[], false);
                let ir = builder.finish(BodyKind::Sheet);
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                    &ir.geometry.surfaces[0].geometry
                else {
                    panic!("a NURBS surface");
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
                let reference = |from: f64, to: f64, density: &dyn Fn(f64) -> f64| {
                    let count: i32 = 20_000;
                    let width = (to - from) / f64::from(count);
                    let mut sum = density(from) + density(to);
                    for index in 1..count {
                        let weight = if index % 2 == 0 { 2.0 } else { 4.0 };
                        sum += weight * density(from + width * f64::from(index));
                    }
                    sum * width / 3.0
                };
                for u in [0.0, 0.3, 1.0] {
                    let column = Column::new(&eval, &chart, u).unwrap();
                    let affine = column
                        .affine(&eval)
                        .unwrap()
                        .expect("an isoline of degree one");
                    if weights_vary {
                        assert!(affine.area(0.0, 1.0).is_none());
                        continue;
                    }
                    assert!(affine.area(-f64::EPSILON, 1.0).is_none());
                    assert!(affine.area(1.0 + f64::EPSILON, 0.0).is_none());
                    let iso = affine.isoline;
                    let span = super::AffineSpan::of(
                        iso,
                        &[iso.controls[0], iso.controls[1]],
                        &[iso.across[0], iso.across[1]],
                        [0.0, 1.0],
                    )
                    .unwrap();
                    for fraction in [0.0, 0.25, 0.6, 1.0] {
                        let full = column.partials(&eval, fraction).unwrap();
                        let fast = span.partials(fraction);
                        assert!(full.point.distance(fast.point) < 1.0e-13);
                        assert!((full.du - fast.du).norm() < 1.0e-12);
                        assert!((full.dv - fast.dv).norm() < 1.0e-12);
                    }
                    for (from, to) in [(0.0, 1.0), (1.0, 0.0), (0.25, 0.75), (0.0, 0.4)] {
                        let area = |s: f64| column.normal(&eval, s).unwrap().norm();
                        let expected = reference(from, to, &area);
                        let (value, error) = affine.area(from, to).expect("a closed form");
                        assert!(
                            (value - expected).abs() <= 1.0e-10 * expected.abs().max(1.0),
                            "{value} against {expected}"
                        );
                        assert!(error.is_finite() && error >= 0.0);
                        assert!(error <= 1.0e-12 * expected.abs().max(1.0));
                        let component = |s: f64| {
                            let partials = column.partials(&eval, s).unwrap();
                            partials.du.cross(partials.dv)
                        };
                        let expected = [
                            reference(from, to, &|s| component(s).x),
                            reference(from, to, &|s| component(s).y),
                            reference(from, to, &|s| component(s).z),
                        ];
                        let (value, error) = affine
                            .orientation(from, to, super::Point3::new(0.0, 0.0, 0.0))
                            .unwrap();
                        for axis in 0..3 {
                            assert!(
                                (value[axis + 1] - expected[axis]).abs()
                                    <= 1.0e-10 * expected[axis].abs().max(1.0)
                            );
                            assert!(error[axis + 1].is_finite() && error[axis + 1] >= 0.0);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn normal_matches_full_polynomial_partials_in_both_directions() {
        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i);
                        let y = f64::from(j);
                        ([x, y, (x + y).sin()], 1.0)
                    })
                    .collect()
            })
            .collect();
        let patch = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("a NURBS surface")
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
        for fixed in [0.0, 0.35, 1.0] {
            for column in [
                Column::new(&eval, &chart, fixed).unwrap(),
                Column::across(&eval, &chart, fixed).unwrap(),
            ] {
                for s in [0.0, 0.47, 1.0] {
                    let full = column.partials(&eval, s).unwrap();
                    let expected = full.du.cross(full.dv);
                    let actual = column.normal(&eval, s).unwrap();
                    assert_eq!(
                        [actual.x.to_bits(), actual.y.to_bits(), actual.z.to_bits()],
                        [
                            expected.x.to_bits(),
                            expected.y.to_bits(),
                            expected.z.to_bits()
                        ]
                    );
                }
            }
        }
    }

    /// A parameter past a domain end by roundoff reads at that end; one
    /// farther out has no value.
    #[test]
    fn a_parameter_past_the_domain_by_roundoff_reads_at_the_end() {
        use super::in_domain;
        use crate::tolerance::DOMAIN_ROUNDOFF_RELATIVE;

        let domain = [0.25, 0.75];
        assert_eq!(in_domain(0.5, domain), Some(0.5));
        assert_eq!(
            in_domain(0.25 - 0.5 * DOMAIN_ROUNDOFF_RELATIVE, domain),
            Some(0.25)
        );
        assert_eq!(
            in_domain(0.75 + 0.5 * DOMAIN_ROUNDOFF_RELATIVE, domain),
            Some(0.75)
        );
        assert_eq!(
            in_domain(0.75 + 2.0 * DOMAIN_ROUNDOFF_RELATIVE, domain),
            None
        );
        assert_eq!(in_domain(0.25 - 1.0e-6, domain), None);
    }

    #[test]
    fn batched_span_power_normal_and_orientation_within_1e12() {
        use super::{nurbs_surface_partials_fast, span_basis_table};
        use crate::quadrature::{gauss_kronrod_nodes, nodes_gk7, NODES, NODES_GK7};

        let mut builder = Builder::new();
        let poly_rows: Vec<Vec<([f64; 3], f64)>> = (0..5)
            .map(|i| {
                (0..5)
                    .map(|j| {
                        let x = f64::from(i) * 1.5 + 100.0;
                        let y = f64::from(j) * 1.2 - 50.0;
                        let z = 0.4 * (x * 0.3).sin() + 0.3 * (y * 0.4).cos();
                        ([x, y, z], 1.0)
                    })
                    .collect()
            })
            .collect();
        let poly_id = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.45, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.55, 1.0, 1.0, 1.0, 1.0]),
            &poly_rows,
        );
        let rat_rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i) + 200.0;
                        let y = f64::from(j) - 75.0;
                        (
                            [x, y, 0.2 * x + 0.1 * y * y],
                            0.8 + 0.3 * f64::from((i + j) % 3),
                        )
                    })
                    .collect()
            })
            .collect();
        let rat_id = builder.nurbs(
            (2, vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            &rat_rows,
        );
        builder.face(&poly_id, Sense::Forward, &[], false);
        builder.face(&rat_id, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);

        let placed = Placement::of(
            cadmpeg_ir::transform::Transform::affine([
                [0.6, -0.8, 0.0, 12.0],
                [0.8, 0.6, 0.0, -7.0],
                [0.0, 0.0, 1.0, 3.0],
            ])
            .expect("transform"),
        )
        .expect("placement");
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);

        for surf_geom in &ir.geometry.surfaces {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                &surf_geom.geometry
            else {
                panic!("nurbs");
            };
            let v_bases = span_basis_table(
                surface.v_knots().as_slice(),
                usize::try_from(surface.v_degree()).expect("deg"),
                surface.v_count(),
            );
            let u_bases = span_basis_table(
                surface.u_knots().as_slice(),
                usize::try_from(surface.u_degree()).expect("deg"),
                surface.u_count(),
            );
            for placement in [Placement::identity(), placed] {
                let chart = Chart::Nurbs(NurbsChart::new(surface, placement).expect("chart"));
                let pass = PassAllowance::new(1 << 28);
                let slice = pass.face_slice();
                let eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &slice,
                };
                for (along_u, span_bounds, bases) in [
                    (false, [0.05, 0.40], v_bases.as_deref()),
                    (true, [0.05, 0.40], u_bases.as_deref()),
                ] {
                    let column = if along_u {
                        Column::across_with_bases(&eval, &chart, 0.3, bases).expect("across")
                    } else {
                        Column::new_with_bases(&eval, &chart, 0.3, bases).expect("col")
                    };

                    let xs15 = gauss_kronrod_nodes(span_bounds[0], span_bounds[1]);
                    let norms15 = column
                        .sample_span_normals_norm::<NODES>(&eval, &xs15)
                        .expect("norm15")
                        .expect("batched");
                    for (&x, &got) in xs15.iter().zip(&norms15) {
                        let expected = column.normal(&eval, x).expect("normal").norm();
                        let rel = (got - expected).abs() / expected.max(1.0e-300);
                        assert!(rel < 1.0e-12, "rel={rel} got={got} expected={expected}");
                    }

                    let xs7 = nodes_gk7(span_bounds[0], span_bounds[1]);
                    let norms7 = column
                        .sample_span_normals_norm::<NODES_GK7>(&eval, &xs7)
                        .expect("norm7")
                        .expect("batched");
                    let mut partials = [super::Partials {
                        point: Point3::new(0.0, 0.0, 0.0),
                        du: Vector3::new(0.0, 0.0, 0.0),
                        dv: Vector3::new(0.0, 0.0, 0.0),
                    }; NODES_GK7];
                    assert!(column
                        .sample_span_partials_into(&eval, &xs7, &mut partials)
                        .expect("partials"));
                    for ((&x, &got), part) in xs7.iter().zip(&norms7).zip(&partials) {
                        let expected = column.normal(&eval, x).expect("normal").norm();
                        let rel = (got - expected).abs() / expected.max(1.0e-300);
                        assert!(rel < 1.0e-12, "rel={rel}");
                        let p_expected = column.partials(&eval, x).expect("partials");
                        assert_eq!(part.point.x.to_bits(), p_expected.point.x.to_bits());
                        assert_eq!(part.du.x.to_bits(), p_expected.du.x.to_bits());
                        assert_eq!(part.dv.z.to_bits(), p_expected.dv.z.to_bits());
                    }
                }
                assert!(nurbs_surface_partials_fast(
                    &eval,
                    surface,
                    0.3,
                    0.4,
                    [[0.0, 1.0], [0.0, 1.0]],
                    placement,
                )
                .expect("partials")
                .is_some());
            }
        }

        // Exact WorkBudget exhaustion parity on batch fallback.
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let chart = Chart::Nurbs(NurbsChart::new(surface, Placement::identity()).expect("chart"));
        let xs7 = nodes_gk7(0.05, 0.40);
        let pass_tiny = PassAllowance::with_limits(1 << 26, 40, 1 << 20);
        let slice_tiny = pass_tiny.face_slice();
        let eval_tiny = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice_tiny,
        };
        let col_tiny = Column::new(&eval_tiny, &chart, 0.3).expect("col");
        assert!(col_tiny
            .sample_span_normals_norm::<NODES_GK7>(&eval_tiny, &xs7)
            .expect("no err")
            .is_none());
    }

    #[test]
    fn nurbs_surface_partials_fast_degree3_and_point_bit_identical() {
        use super::{
            contract_surface_partials, nurbs_surface_partials_fast_with_hint,
            nurbs_surface_point_fast, SurfaceEvalPoint, MAX_COLUMN_DEGREE,
        };

        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..5)
            .map(|i| {
                (0..5)
                    .map(|j| {
                        let x = f64::from(i) * 1.1;
                        let y = f64::from(j) * 0.9;
                        (
                            [x, y, (x * 0.6 + y * 0.4).sin()],
                            0.7 + 0.2 * f64::from((i * 3 + j) % 4),
                        )
                    })
                    .collect()
            })
            .collect();
        let patch = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let placed = Placement::of(
            cadmpeg_ir::transform::Transform::affine([
                [0.6, -0.8, 0.0, 10.0],
                [0.8, 0.6, 0.0, -4.0],
                [0.0, 0.0, 1.0, 2.0],
            ])
            .expect("transform"),
        )
        .expect("placement");
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let domain = [[0.0, 1.0], [0.0, 1.0]];
        let u_knots = surface.u_knots().as_slice();
        let v_knots = surface.v_knots().as_slice();

        for placement in [Placement::identity(), placed] {
            let mut hint = None;
            for (u, v) in [
                (0.0, 0.0),
                (0.15, 0.15),
                (0.25, 0.25),
                (0.49, 0.39),
                (0.75, 0.85),
                (0.15, 0.85),
                (1.0, 1.0),
            ] {
                let fast = nurbs_surface_partials_fast_with_hint(
                    &eval, surface, u, v, domain, placement, &mut hint,
                )
                .expect("fast")
                .expect("some");
                let u_span = super::span(u_knots, 3, surface.u_count(), u).expect("uspan");
                let v_span = super::span(v_knots, 3, surface.v_count(), v).expect("vspan");
                let generic_at = SurfaceEvalPoint {
                    u_knots,
                    v_knots,
                    u_degree: 3,
                    v_degree: 3,
                    u_span,
                    v_span,
                    u,
                    v,
                    placement,
                };
                let generic = contract_surface_partials::<{ MAX_COLUMN_DEGREE + 1 }>(
                    &eval,
                    surface,
                    &generic_at,
                    true,
                )
                .expect("generic")
                .expect("some");
                assert_eq!(fast.point.x.to_bits(), generic.point.x.to_bits());
                assert_eq!(fast.point.y.to_bits(), generic.point.y.to_bits());
                assert_eq!(fast.point.z.to_bits(), generic.point.z.to_bits());
                assert_eq!(fast.du.x.to_bits(), generic.du.x.to_bits());
                assert_eq!(fast.du.y.to_bits(), generic.du.y.to_bits());
                assert_eq!(fast.du.z.to_bits(), generic.du.z.to_bits());
                assert_eq!(fast.dv.x.to_bits(), generic.dv.x.to_bits());
                assert_eq!(fast.dv.y.to_bits(), generic.dv.y.to_bits());
                assert_eq!(fast.dv.z.to_bits(), generic.dv.z.to_bits());

                let pt = nurbs_surface_point_fast(&eval, surface, u, v, domain, placement)
                    .expect("pt")
                    .expect("some");
                assert_eq!(pt.x.to_bits(), generic.point.x.to_bits());
                assert_eq!(pt.y.to_bits(), generic.point.y.to_bits());
                assert_eq!(pt.z.to_bits(), generic.point.z.to_bits());
            }
        }
    }

    #[test]
    fn const_degree_basis_and_isoline_zero_ulp() {
        use super::{
            basis, basis_order, basis_sized, basis_values_only, basis_values_order,
            basis_values_sized, contract_surface_partials, contract_surface_partials_fixed,
            f64_from_index, nurbs_surface_partials_fast_in_domain_with_hint, span, Isoline,
            SurfaceEvalPoint, MAX_COLUMN_DEGREE,
        };
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};

        fn knots_for(degree: usize, count: usize, periodic: bool) -> Vec<f64> {
            if periodic {
                (0..=count + degree)
                    .map(|i| f64_from_index(i).unwrap() * 0.25)
                    .collect()
            } else {
                let mut knots = vec![0.0; degree + 1];
                let interior = count - (degree + 1);
                for i in 1..=interior {
                    knots.push(f64_from_index(i).unwrap() / f64_from_index(interior + 1).unwrap());
                }
                knots.extend(std::iter::repeat_n(1.0, degree + 1));
                knots
            }
        }

        // 1. Const-degree Cox-de Boor basis_order::<N, P> (P = 1..=5) vs reference basis_sized.
        for (p, n) in [(1_usize, 2_usize), (2, 3), (3, 4), (4, 5), (5, 6)] {
            for periodic in [false, true] {
                let count = p + 4;
                let knots = knots_for(p, count, periodic);
                let low = knots[p];
                let high = knots[count];
                for step in 0..=8 {
                    let t = low + (high - low) * f64::from(step) / 8.0;
                    let s = span(&knots, p, count, t).expect("span");
                    let mut ref_vals = [0.0; MAX_COLUMN_DEGREE + 1];
                    let mut ref_slps = [0.0; MAX_COLUMN_DEGREE + 1];
                    assert!(basis_sized::<{ MAX_COLUMN_DEGREE + 1 }>(
                        &knots,
                        p,
                        s,
                        t,
                        &mut ref_vals,
                        &mut ref_slps
                    ));
                    let mut got_vals = [0.0; 6];
                    let mut got_slps = [0.0; 6];
                    let ok = match p {
                        1 => basis_order::<2, 1>(&knots, s, t, &mut got_vals, &mut got_slps),
                        2 => basis_order::<3, 2>(&knots, s, t, &mut got_vals, &mut got_slps),
                        3 => basis_order::<4, 3>(&knots, s, t, &mut got_vals, &mut got_slps),
                        4 => basis_order::<5, 4>(&knots, s, t, &mut got_vals, &mut got_slps),
                        5 => basis_order::<6, 5>(&knots, s, t, &mut got_vals, &mut got_slps),
                        _ => panic!("unexpected branch"),
                    };
                    assert!(ok);
                    for r in 0..n {
                        assert_eq!(got_vals[r].to_bits(), ref_vals[r].to_bits());
                        assert_eq!(got_slps[r].to_bits(), ref_slps[r].to_bits());
                    }

                    let mut ref_only = [0.0; MAX_COLUMN_DEGREE + 1];
                    assert!(basis_values_sized::<{ MAX_COLUMN_DEGREE + 1 }>(
                        &knots,
                        p,
                        s,
                        t,
                        &mut ref_only
                    ));
                    let mut got_only = [0.0; 6];
                    let ok_only = match p {
                        1 => basis_values_order::<2, 1>(&knots, s, t, &mut got_only),
                        2 => basis_values_order::<3, 2>(&knots, s, t, &mut got_only),
                        3 => basis_values_order::<4, 3>(&knots, s, t, &mut got_only),
                        4 => basis_values_order::<5, 4>(&knots, s, t, &mut got_only),
                        5 => basis_values_order::<6, 5>(&knots, s, t, &mut got_only),
                        _ => panic!("unexpected branch"),
                    };
                    assert!(ok_only);
                    for r in 0..n {
                        assert_eq!(got_only[r].to_bits(), ref_only[r].to_bits());
                    }
                    let mut disp_only = [0.0; 6];
                    assert!(basis_values_only(&knots, p, s, t, &mut disp_only));
                    for r in 0..n {
                        assert_eq!(disp_only[r].to_bits(), ref_only[r].to_bits());
                    }
                }
            }
        }

        // 2. Fixed-degree contract_surface_partials_fixed and direct pole-grid Isoline::new.
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let empty_ir = crate::test_support::builders::Builder::new().finish(BodyKind::Sheet);
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&empty_ir);
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let placed = Placement::of(
            cadmpeg_ir::transform::Transform::affine([
                [0.6, -0.8, 0.0, 4.0],
                [0.8, 0.6, 0.0, -3.0],
                [0.0, 0.0, 1.0, 2.0],
            ])
            .unwrap(),
        )
        .unwrap();

        for (pu, pv) in [(3_usize, 3_usize), (3, 2), (2, 3), (2, 2), (1, 3), (3, 1)] {
            for rational in [false, true] {
                for periodic in [false, true] {
                    let u_count = pu + 3;
                    let v_count = pv + 3;
                    let u_knots = knots_for(pu, u_count, periodic);
                    let v_knots = knots_for(pv, v_count, periodic);
                    let u_dom = [u_knots[pu], u_knots[u_count]];
                    let v_dom = [v_knots[pv], v_knots[v_count]];
                    let point_rows: Vec<Vec<Point3>> = (0..u_count)
                        .map(|i| {
                            (0..v_count)
                                .map(|j| {
                                    let x = f64_from_index(i).unwrap() * 1.3;
                                    let y = f64_from_index(j).unwrap() * 1.1;
                                    let z = if rational {
                                        0.25 * (x + y).sin()
                                    } else {
                                        0.25 * (x + y).cos()
                                    };
                                    Point3::new(x, y, z)
                                })
                                .collect()
                        })
                        .collect();
                    let weight_rows = rational.then(|| {
                        (0..u_count)
                            .map(|i| {
                                (0..v_count)
                                    .map(|j| 0.75 + 0.15 * f64_from_index((i + 2 * j) % 5).unwrap())
                                    .collect()
                            })
                            .collect()
                    });
                    let surface = NurbsSurface::from_lanes(
                        NurbsSurfaceAxis::new(
                            u32::try_from(pu).unwrap(),
                            u_knots.clone(),
                            periodic,
                        ),
                        NurbsSurfaceAxis::new(
                            u32::try_from(pv).unwrap(),
                            v_knots.clone(),
                            periodic,
                        ),
                        NurbsSurfaceLanes::new(point_rows, weight_rows),
                        false,
                    )
                    .unwrap();

                    for placement in [Placement::identity(), placed] {
                        let u = u_dom[0] + (u_dom[1] - u_dom[0]) * 0.37;
                        let v = v_dom[0] + (v_dom[1] - v_dom[0]) * 0.61;
                        let u_span = span(&u_knots, pu, u_count, u).unwrap();
                        let v_span = span(&v_knots, pv, v_count, v).unwrap();
                        let at = SurfaceEvalPoint {
                            u_knots: &u_knots,
                            v_knots: &v_knots,
                            u_degree: pu,
                            v_degree: pv,
                            u_span,
                            v_span,
                            u,
                            v,
                            placement,
                        };
                        let generic = contract_surface_partials::<{ MAX_COLUMN_DEGREE + 1 }>(
                            &eval, &surface, &at, true,
                        )
                        .unwrap()
                        .unwrap();
                        let fixed = match (pu, pv, rational) {
                            (3, 3, false) => contract_surface_partials_fixed::<3, 3, 4, 4, false>(
                                &eval, &surface, &at, true,
                            ),
                            (3, 3, true) => contract_surface_partials_fixed::<3, 3, 4, 4, true>(
                                &eval, &surface, &at, true,
                            ),
                            (3, 2, false) => contract_surface_partials_fixed::<3, 2, 4, 3, false>(
                                &eval, &surface, &at, true,
                            ),
                            (3, 2, true) => contract_surface_partials_fixed::<3, 2, 4, 3, true>(
                                &eval, &surface, &at, true,
                            ),
                            (2, 3, false) => contract_surface_partials_fixed::<2, 3, 3, 4, false>(
                                &eval, &surface, &at, true,
                            ),
                            (2, 3, true) => contract_surface_partials_fixed::<2, 3, 3, 4, true>(
                                &eval, &surface, &at, true,
                            ),
                            (2, 2, false) => contract_surface_partials_fixed::<2, 2, 3, 3, false>(
                                &eval, &surface, &at, true,
                            ),
                            (2, 2, true) => contract_surface_partials_fixed::<2, 2, 3, 3, true>(
                                &eval, &surface, &at, true,
                            ),
                            (1, 3, false) => contract_surface_partials_fixed::<1, 3, 2, 4, false>(
                                &eval, &surface, &at, true,
                            ),
                            (1, 3, true) => contract_surface_partials_fixed::<1, 3, 2, 4, true>(
                                &eval, &surface, &at, true,
                            ),
                            (3, 1, false) => contract_surface_partials_fixed::<3, 1, 4, 2, false>(
                                &eval, &surface, &at, true,
                            ),
                            (3, 1, true) => contract_surface_partials_fixed::<3, 1, 4, 2, true>(
                                &eval, &surface, &at, true,
                            ),
                            _ => panic!("unexpected branch"),
                        }
                        .unwrap()
                        .unwrap();
                        assert_eq!(fixed.point.x.to_bits(), generic.point.x.to_bits());
                        assert_eq!(fixed.point.y.to_bits(), generic.point.y.to_bits());
                        assert_eq!(fixed.point.z.to_bits(), generic.point.z.to_bits());
                        assert_eq!(fixed.du.x.to_bits(), generic.du.x.to_bits());
                        assert_eq!(fixed.du.y.to_bits(), generic.du.y.to_bits());
                        assert_eq!(fixed.du.z.to_bits(), generic.du.z.to_bits());
                        assert_eq!(fixed.dv.x.to_bits(), generic.dv.x.to_bits());
                        assert_eq!(fixed.dv.y.to_bits(), generic.dv.y.to_bits());
                        assert_eq!(fixed.dv.z.to_bits(), generic.dv.z.to_bits());

                        let mut hint = None;
                        let via_hint = nurbs_surface_partials_fast_in_domain_with_hint(
                            &eval,
                            &surface,
                            u,
                            v,
                            [u_dom, v_dom],
                            placement,
                            &mut hint,
                        )
                        .unwrap()
                        .unwrap();
                        assert_eq!(via_hint.point.x.to_bits(), generic.point.x.to_bits());
                        assert_eq!(via_hint.du.y.to_bits(), generic.du.y.to_bits());
                        assert_eq!(via_hint.dv.z.to_bits(), generic.dv.z.to_bits());

                        // Isoline::new vs dynamic surface.pole(row, j) / surface.weight(row, j) loop.
                        for offset_distance in [None, Some(0.5)] {
                            let iso = Isoline::new(
                                &eval,
                                &surface,
                                u,
                                [u_dom, v_dom],
                                placement,
                                offset_distance,
                                super::IsolineSlice {
                                    span_bases: None,
                                    range: None,
                                },
                            )
                            .unwrap()
                            .unwrap();
                            let mut ref_vals = [0.0; MAX_COLUMN_DEGREE + 1];
                            let mut ref_slps = [0.0; MAX_COLUMN_DEGREE + 1];
                            let mut ref_curv = [0.0; MAX_COLUMN_DEGREE + 1];
                            assert!(basis(&u_knots, pu, u_span, u, &mut ref_vals, &mut ref_slps));
                            if offset_distance.is_some() {
                                assert!(super::second_basis(
                                    &u_knots,
                                    pu,
                                    u_span,
                                    u,
                                    &mut ref_curv
                                ));
                            }
                            for j in 0..v_count {
                                let mut ref_c = if rational || offset_distance.is_some() {
                                    [0.0; 4]
                                } else {
                                    [0.0, 0.0, 0.0, 1.0]
                                };
                                let mut ref_a = [0.0; 4];
                                let mut ref_t = [0.0; 4];
                                for r in 0..=pu {
                                    let row = u_span + r - pu;
                                    let pole = surface.pole(row, j).unwrap().get();
                                    let w = if rational {
                                        surface
                                            .weight(row, j)
                                            .map_or(1.0, cadmpeg_ir::scalar::NonZeroReal::get)
                                    } else {
                                        1.0
                                    };
                                    let homog = [pole.x * w, pole.y * w, pole.z * w, w];
                                    for lane in 0..4 {
                                        if lane < 3 || rational || offset_distance.is_some() {
                                            ref_c[lane] += ref_vals[r] * homog[lane];
                                        }
                                        if lane < 3 || rational || offset_distance.is_some() {
                                            ref_a[lane] += ref_slps[r] * homog[lane];
                                        }
                                        if offset_distance.is_some() {
                                            ref_t[lane] += ref_curv[r] * homog[lane];
                                        }
                                    }
                                }
                                let got_c = iso.controls.get(j).unwrap();
                                let got_a = iso.across.get(j).unwrap();
                                for lane in 0..4 {
                                    assert_eq!(got_c[lane].to_bits(), ref_c[lane].to_bits());
                                    assert_eq!(got_a[lane].to_bits(), ref_a[lane].to_bits());
                                }
                                if let Some(twice) = &iso.twice_across {
                                    for lane in 0..4 {
                                        assert_eq!(twice[j][lane].to_bits(), ref_t[lane].to_bits());
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn pcurve_span_power_within_1e12_and_exact_work_charge() {
        use super::{pcurve_fast_eval, PcurveSpanPower};
        use cadmpeg_ir::eval::decode::pcurve_uv;
        use cadmpeg_ir::eval::pcurve_point_and_tangent;
        use cadmpeg_ir::geometry::pcurve::{
            PcurveGeometry, PcurveNurbs, PcurveNurbsPoles, WeightedPole2,
        };
        use cadmpeg_ir::math::Point2;
        use cadmpeg_ir::scalar::NonZeroReal;

        let rel_err = |a: f64, b: f64| {
            let denom = b.abs().max(1.0e-300);
            if a == b {
                0.0
            } else {
                (a - b).abs() / denom
            }
        };

        let cases: Vec<(&str, PcurveGeometry)> = vec![
            (
                "poly_deg1",
                PcurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::new(
                        1,
                        vec![0.0, 0.0, 0.35, 1.0, 1.0],
                        PcurveNurbsPoles::Polynomial {
                            points: vec![
                                Point2::new(1.2, 2.3),
                                Point2::new(2.7, 3.1),
                                Point2::new(4.0, 5.4),
                            ],
                        },
                        false,
                    )
                    .expect("deg1"),
                },
            ),
            (
                "poly_deg2",
                PcurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::new(
                        2,
                        vec![0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0],
                        PcurveNurbsPoles::Polynomial {
                            points: vec![
                                Point2::new(1.0, 2.0),
                                Point2::new(1.8, 3.4),
                                Point2::new(2.9, 2.7),
                                Point2::new(4.2, 4.1),
                            ],
                        },
                        false,
                    )
                    .expect("deg2"),
                },
            ),
            (
                "poly_deg3",
                PcurveGeometry::Nurbs {
                    nurbs: PcurveNurbs::new(
                        3,
                        vec![0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0, 1.0],
                        PcurveNurbsPoles::Polynomial {
                            points: vec![
                                Point2::new(10.1, 20.2),
                                Point2::new(11.3, 22.0),
                                Point2::new(12.9, 21.1),
                                Point2::new(14.5, 23.4),
                                Point2::new(15.2, 25.0),
                                Point2::new(16.8, 24.3),
                            ],
                        },
                        false,
                    )
                    .expect("deg3"),
                },
            ),
        ];

        let builder = Builder::new();
        let ir = builder.finish(BodyKind::Sheet);
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let mut max_rel = 0.0_f64;
        let ts = [0.0, 0.05, 0.2, 0.35, 0.49, 0.65, 0.82, 0.99, 1.0];

        for (label, geometry) in &cases {
            let mut cache: Option<PcurveSpanPower> = None;
            let mut fast_hits = 0_usize;
            for &t in &ts {
                let before_fast = eval.work.slice().consumed();
                let fast =
                    pcurve_fast_eval(&eval, geometry, t, true, &mut cache).expect("fast eval ok");
                let consumed_fast = eval.work.slice().consumed() - before_fast;

                let before_ref = eval.work.slice().consumed();
                let expected = eval
                    .work
                    .evaluate(&ctx, |admission| {
                        Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(
                            pcurve_point_and_tangent(admission, geometry, t),
                        )
                    })
                    .expect("ref eval ok");
                let consumed_ref = eval.work.slice().consumed() - before_ref;
                let ref_pt = expected.point.expect("ref pt").get();
                let ref_tan = expected.tangent.expect("ref tan").get();

                if let Some((got_uv, got_duv)) = fast {
                    fast_hits += 1;
                    assert_eq!(
                        consumed_fast, consumed_ref,
                        "{label} t={t}: fast charge {consumed_fast} != ref charge {consumed_ref}"
                    );
                    for (got, want) in [
                        (got_uv[0], ref_pt.u),
                        (got_uv[1], ref_pt.v),
                        (got_duv[0], ref_tan.u),
                        (got_duv[1], ref_tan.v),
                    ] {
                        let err = rel_err(got, want);
                        max_rel = max_rel.max(err);
                        assert!(
                            err <= 1.0e-12,
                            "{label} t={t}: rel={err} got={got} want={want}"
                        );
                    }
                    // Also check point-only path matches pcurve_uv charge bound and tolerance.
                    let before_uv = eval.work.slice().consumed();
                    let fast_uv = pcurve_fast_eval(&eval, geometry, t, false, &mut cache)
                        .expect("fast uv")
                        .expect("fast uv hit")
                        .0;
                    let consumed_uv = eval.work.slice().consumed() - before_uv;
                    let before_ref_uv = eval.work.slice().consumed();
                    let ref_uv = eval
                        .work
                        .evaluate(&ctx, |admission| pcurve_uv(admission, geometry, t))
                        .expect("ref uv")
                        .get();
                    let consumed_ref_uv = eval.work.slice().consumed() - before_ref_uv;
                    assert_eq!(consumed_uv, consumed_ref_uv, "{label} uv charge mismatch");
                    assert!(rel_err(fast_uv[0], ref_uv.u) <= 1.0e-12);
                    assert!(rel_err(fast_uv[1], ref_uv.v) <= 1.0e-12);
                } else {
                    assert_eq!(consumed_fast, 0, "{label} t={t}: fallback must not charge");
                }
            }
            assert!(
                fast_hits >= 5,
                "{label}: expected fast hits, got {fast_hits}"
            );
        }
        assert!(max_rel <= 1.0e-12, "max_rel={max_rel}");

        // Equal-weight rational pcurve, translated rational pcurve, and
        // constant-coordinate degree-2 polynomial pcurve (which triggers
        // coordinate-lane replays in `LaneProductSums`) all fall back cleanly
        // with zero charge.
        let fallback_cases = [
            PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    2,
                    vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
                    PcurveNurbsPoles::Rational {
                        points: vec![
                            WeightedPole2 {
                                point: Point2::new(1.0, 2.0),
                                weight: NonZeroReal::new(2.0).expect("w"),
                            },
                            WeightedPole2 {
                                point: Point2::new(2.0, 3.0),
                                weight: NonZeroReal::new(2.0).expect("w"),
                            },
                            WeightedPole2 {
                                point: Point2::new(3.0, 2.5),
                                weight: NonZeroReal::new(2.0).expect("w"),
                            },
                            WeightedPole2 {
                                point: Point2::new(4.0, 4.0),
                                weight: NonZeroReal::new(2.0).expect("w"),
                            },
                        ],
                    },
                    false,
                )
                .expect("eq_rat"),
            },
            PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    PcurveNurbsPoles::Rational {
                        points: vec![
                            WeightedPole2 {
                                point: Point2::new(1_000_000.0, 0.0),
                                weight: NonZeroReal::new(1.3).expect("w"),
                            },
                            WeightedPole2 {
                                point: Point2::new(1_000_001.0, 0.0),
                                weight: NonZeroReal::new(1.7).expect("w"),
                            },
                        ],
                    },
                    false,
                )
                .expect("trans_rat"),
            },
            PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::new(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    PcurveNurbsPoles::Polynomial {
                        points: vec![
                            Point2::new(5.0, 1.0),
                            Point2::new(5.0, 2.5),
                            Point2::new(5.0, 4.0),
                        ],
                    },
                    false,
                )
                .expect("const_u"),
            },
        ];
        for geom in &fallback_cases {
            let mut fb_cache = None;
            let before_fb = eval.work.slice().consumed();
            assert!(pcurve_fast_eval(&eval, geom, 0.25, true, &mut fb_cache)
                .expect("fb ok")
                .is_none());
            assert_eq!(eval.work.slice().consumed(), before_fb);
        }

        // High weight ratio (> 64) falls back cleanly with zero charge.
        let high_weight = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                PcurveNurbsPoles::Rational {
                    points: vec![
                        WeightedPole2 {
                            point: Point2::new(1.0, 2.0),
                            weight: NonZeroReal::new(1.0).expect("w"),
                        },
                        WeightedPole2 {
                            point: Point2::new(2.0, 3.0),
                            weight: NonZeroReal::new(100.0).expect("w"),
                        },
                        WeightedPole2 {
                            point: Point2::new(3.0, 2.0),
                            weight: NonZeroReal::new(1.0).expect("w"),
                        },
                    ],
                },
                false,
            )
            .expect("hw"),
        };
        let mut hw_cache = None;
        let before_hw = eval.work.slice().consumed();
        assert!(
            pcurve_fast_eval(&eval, &high_weight, 0.5, true, &mut hw_cache)
                .expect("hw ok")
                .is_none()
        );
        assert_eq!(eval.work.slice().consumed(), before_hw);

        // Degree > 3 falls back cleanly with zero charge.
        let deg4 = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::new(
                4,
                vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
                PcurveNurbsPoles::Polynomial {
                    points: (0..5)
                        .map(|i| Point2::new(f64::from(i) + 1.0, f64::from(i * i) + 1.0))
                        .collect(),
                },
                false,
            )
            .expect("deg4"),
        };
        let mut d4_cache = None;
        assert!(pcurve_fast_eval(&eval, &deg4, 0.5, true, &mut d4_cache)
            .expect("d4 ok")
            .is_none());

        // Tight WorkBudget parity: when remaining < exact charge, fast path
        // falls back without charging so exact exhaustion matches reference.
        let (_, deg3_geom) = &cases[2];
        let pass_tight = PassAllowance::with_limits(1 << 26, 50, 1 << 20);
        let slice_tight = pass_tight.face_slice();
        let eval_tight = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice_tight,
        };
        let mut tight_cache = None;
        assert!(
            pcurve_fast_eval(&eval_tight, deg3_geom, 0.5, true, &mut tight_cache)
                .expect("no err on fallback")
                .is_none()
        );
        assert_eq!(eval_tight.work.slice().consumed(), 0);
        let ref_tight = eval_tight.work.evaluate(&ctx, |admission| {
            Ok::<_, cadmpeg_ir::eval::EvaluationFailure<Point2>>(pcurve_point_and_tangent(
                admission, deg3_geom, 0.5,
            ))
        });
        assert!(
            matches!(
                ref_tight,
                Ok(out) if matches!(out.point, Err(cadmpeg_ir::eval::EvaluationFailure::WorkExhausted))
            ),
            "expected WorkExhausted on tight budget"
        );
    }

    #[test]
    fn curve_span_power_and_surface_sample_batch_within_1e12_and_bit_exact() {
        use super::{
            nurbs_curve_point_and_tangent_cached, nurbs_curve_point_and_tangent_fast,
            CurveSpanPower, SpanPower,
        };
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};

        let rel_err = |a: f64, b: f64| {
            let denom = b.abs().max(1.0e-300);
            if a == b {
                0.0
            } else {
                (a - b).abs() / denom
            }
        };

        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..5)
            .map(|i| {
                (0..5)
                    .map(|j| {
                        let x = f64::from(i) * 1.2 + 50.0;
                        let y = f64::from(j) * 1.1 - 30.0;
                        let z = 0.5 * (x * 0.2).sin() + 0.4 * (y * 0.3).cos();
                        ([x, y, z], 0.8 + 0.25 * f64::from((i + j) % 3))
                    })
                    .collect()
            })
            .collect();
        let surf_id = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 0.45, 1.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        builder.face(&surf_id, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Sheet);
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(1 << 28);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };

        // Test CurveSpanPower for polynomial and rational degree-3 curves.
        let poly_curve = NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(10.0, 20.0, 30.0),
                    Point3::new(11.2, 21.5, 30.8),
                    Point3::new(12.5, 22.1, 32.0),
                    Point3::new(14.0, 23.8, 31.4),
                    Point3::new(15.3, 24.9, 33.1),
                ],
            },
            false,
        )
        .expect("poly curve");
        let rat_curve = NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.45, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::Rational {
                points: vec![
                    WeightedPole3 {
                        point: Point3::new(5.0, 8.0, 12.0),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(1.0).expect("w"),
                    },
                    WeightedPole3 {
                        point: Point3::new(6.1, 9.4, 13.2),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(2.5).expect("w"),
                    },
                    WeightedPole3 {
                        point: Point3::new(7.4, 10.0, 12.8),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(0.8).expect("w"),
                    },
                    WeightedPole3 {
                        point: Point3::new(8.9, 11.7, 14.3),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(1.9).expect("w"),
                    },
                    WeightedPole3 {
                        point: Point3::new(10.2, 12.5, 15.1),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(1.1).expect("w"),
                    },
                ],
            },
            false,
        )
        .expect("rat curve");
        let placed = Placement::of(
            cadmpeg_ir::transform::Transform::affine([
                [0.6, -0.8, 0.0, 12.0],
                [0.8, 0.6, 0.0, -7.0],
                [0.0, 0.0, 1.0, 3.0],
            ])
            .expect("transform"),
        )
        .expect("placement");

        for curve in [&poly_curve, &rat_curve] {
            for placement in [Placement::identity(), placed] {
                let cache = std::sync::Mutex::new(None::<CurveSpanPower>);
                for &t in &[0.0, 0.1, 0.25, 0.39, 0.45, 0.7, 0.95, 1.0] {
                    let before_c = eval.work.slice().consumed();
                    let (cp, ct) = nurbs_curve_point_and_tangent_cached(
                        &eval,
                        curve,
                        t,
                        placement,
                        Some(&cache),
                    )
                    .expect("cached ok")
                    .expect("cached some");
                    let used_c = eval.work.slice().consumed() - before_c;

                    let before_f = eval.work.slice().consumed();
                    let (fp, ft) = nurbs_curve_point_and_tangent_fast(&eval, curve, t, placement)
                        .expect("fast ok")
                        .expect("fast some");
                    let used_f = eval.work.slice().consumed() - before_f;
                    assert_eq!(used_c, used_f, "curve work charge mismatch");
                    for (got, want) in [
                        (cp.x, fp.x),
                        (cp.y, fp.y),
                        (cp.z, fp.z),
                        (ct.x, ft.x),
                        (ct.y, ft.y),
                        (ct.z, ft.z),
                    ] {
                        assert!(rel_err(got, want) <= 1.0e-12, "got={got} want={want}");
                    }
                }
            }
        }

        // Translated rational degree-1 3D curve must be rejected by the
        // reference-scale guard so `nurbs_curve_point_and_tangent_cached`
        // falls back cleanly to `nurbs_curve_point_and_tangent_fast`.
        let translated_rat_curve = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            NurbsPoles3::Rational {
                points: vec![
                    WeightedPole3 {
                        point: Point3::new(1_000_000.0, 0.0, 0.0),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(1.3).expect("w"),
                    },
                    WeightedPole3 {
                        point: Point3::new(1_000_001.0, 0.0, 0.0),
                        weight: cadmpeg_ir::scalar::NonZeroReal::new(1.7).expect("w"),
                    },
                ],
            },
            false,
        )
        .expect("translated rat curve");
        let translated_power = CurveSpanPower::of(&translated_rat_curve, 1).expect("power");
        assert!(
            translated_power.sample_local(0.25).is_none(),
            "translated rational curve must fall back under reference-scale guard"
        );
        let translated_cache = std::sync::Mutex::new(None::<CurveSpanPower>);
        let (tcp, tct) = nurbs_curve_point_and_tangent_cached(
            &eval,
            &translated_rat_curve,
            0.25,
            Placement::identity(),
            Some(&translated_cache),
        )
        .expect("cached ok")
        .expect("cached some");
        let (tfp, tft) = nurbs_curve_point_and_tangent_fast(
            &eval,
            &translated_rat_curve,
            0.25,
            Placement::identity(),
        )
        .expect("fast ok")
        .expect("fast some");
        assert_eq!(tcp.x.to_bits(), tfp.x.to_bits());
        assert_eq!(tct.x.to_bits(), tft.x.to_bits());
        assert!(
            translated_power
                .sample_speeds_batch(&[0.1, 0.25, 0.5, 0.75], Placement::identity())
                .is_none(),
            "translated rational curve must fall back under reference-scale guard"
        );
        let (tp, terr) = translated_power
            .sample_point_local(0.25)
            .expect("translated point accurate relative to |reference|");
        assert!(rel_err(tp.x, tfp.x) <= 1.0e-12);
        assert!(
            (tp.x - tfp.x).abs() <= terr,
            "error bound {terr} must cover |{} - {}|",
            tp.x,
            tfp.x
        );

        // Verify CurveSpanPower::sample_speeds_batch is bit-identical to scalar tangent norm.
        for curve in [&poly_curve, &rat_curve] {
            for placement in [Placement::identity(), placed] {
                let power = CurveSpanPower::of(curve, 3).expect("span 3 power");
                let xs8 = [0.02, 0.04, 0.06, 0.08, 0.10, 0.12, 0.14, 0.16];
                let all_local_ok = xs8.iter().all(|&t| power.sample_local(t).is_some());
                match power.sample_speeds_batch(&xs8, placement) {
                    Some(speeds) => {
                        for (i, &speed) in speeds.iter().enumerate() {
                            let (_, tangent) = power.sample_local(xs8[i]).expect("local");
                            let want = placement.vector(tangent).norm();
                            assert_eq!(speed.to_bits(), want.to_bits());
                        }
                    }
                    None => assert!(!all_local_ok, "expected batch to match sample_local"),
                }
            }
        }
        // Strictly monotone cubic curve must hit the batched speed path.
        let mono_curve = NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 2.0, 1.5),
                    Point3::new(3.0, 5.0, 4.0),
                    Point3::new(6.0, 9.0, 8.0),
                ],
            },
            false,
        )
        .expect("mono curve");
        let mono_power = CurveSpanPower::of(&mono_curve, 3).expect("mono power");
        let xs8 = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8];
        let speeds = mono_power
            .sample_speeds_batch(&xs8, placed)
            .expect("mono speeds batch");
        for (i, &speed) in speeds.iter().enumerate() {
            let (_, tangent) = mono_power.sample_local(xs8[i]).expect("mono local");
            assert_eq!(speed.to_bits(), placed.vector(tangent).norm().to_bits());
        }

        // Verify SpanPower::sample_batch::<15> and <7> are bit-identical to scalar sample.
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let chart = Chart::Nurbs(NurbsChart::new(surface, placed).expect("chart"));
        let column = Column::new(&eval, &chart, 0.3).expect("column");
        let isoline = column.isoline.as_ref().expect("isoline");
        let span_idx = isoline.span_for_interval(0.05, 0.40).expect("span");
        let power = SpanPower::of(isoline, span_idx).expect("power");
        let xs15 = crate::quadrature::gauss_kronrod_nodes(0.05, 0.40);
        let (pts, alongs, acrosses) = power.sample_batch(&xs15, true, true).expect("batch15");
        for i in 0..15 {
            let (sp, sa, sc) = power.sample(xs15[i], true, true).expect("scalar");
            assert_eq!(pts[i].x.to_bits(), sp.x.to_bits());
            assert_eq!(pts[i].y.to_bits(), sp.y.to_bits());
            assert_eq!(pts[i].z.to_bits(), sp.z.to_bits());
            assert_eq!(alongs[i].x.to_bits(), sa.x.to_bits());
            assert_eq!(alongs[i].y.to_bits(), sa.y.to_bits());
            assert_eq!(alongs[i].z.to_bits(), sa.z.to_bits());
            assert_eq!(acrosses[i].x.to_bits(), sc.x.to_bits());
            assert_eq!(acrosses[i].y.to_bits(), sc.y.to_bits());
            assert_eq!(acrosses[i].z.to_bits(), sc.z.to_bits());
        }

        // Verify K ∈ {2, 3, 4, 5, 6, 8} dispatch in sample_span_partials_into
        // and fused sample_span_orientation_flux match scalar evaluation bit-for-bit.
        let origin = Point3::new(-3.0, 2.0, -5.0);
        let all_xs = [0.05, 0.10, 0.15, 0.20, 0.25, 0.30, 0.35, 0.40];
        let mut buf = [super::Partials {
            point: Point3::new(0.0, 0.0, 0.0),
            du: Vector3::new(0.0, 0.0, 0.0),
            dv: Vector3::new(0.0, 0.0, 0.0),
        }; 8];
        for len in [2_usize, 3, 4, 5, 6, 8] {
            assert!(column
                .sample_span_partials_into(&eval, &all_xs[..len], &mut buf[..len])
                .expect("batch partials ok"));
            for i in 0..len {
                let (sp, sa, sc) = power.sample(all_xs[i], true, true).expect("scalar");
                assert_eq!(buf[i].point.x.to_bits(), sp.x.to_bits());
                assert_eq!(buf[i].point.y.to_bits(), sp.y.to_bits());
                assert_eq!(buf[i].point.z.to_bits(), sp.z.to_bits());
                assert_eq!(buf[i].du.x.to_bits(), sc.x.to_bits());
                assert_eq!(buf[i].du.y.to_bits(), sc.y.to_bits());
                assert_eq!(buf[i].du.z.to_bits(), sc.z.to_bits());
                assert_eq!(buf[i].dv.x.to_bits(), sa.x.to_bits());
                assert_eq!(buf[i].dv.y.to_bits(), sa.y.to_bits());
                assert_eq!(buf[i].dv.z.to_bits(), sa.z.to_bits());
            }
        }
        let flux8 = column
            .sample_span_orientation_flux(&eval, &all_xs, origin)
            .expect("flux ok")
            .expect("flux some");
        for i in 0..8 {
            let normal = buf[i].du.cross(buf[i].dv);
            let d = buf[i].point.vector_from(origin);
            let want = [d.dot(normal) / 3.0, normal.x, normal.y, normal.z];
            for k in 0..4 {
                assert_eq!(flux8[i][k].to_bits(), want[k].to_bits());
            }
        }

        // Verify range-restricted Isoline contracts fewer poles, keeps identical
        // work charge, and evaluates bit-identically inside the restricted range.
        let mut multi_builder = Builder::new();
        let multi_rows: Vec<Vec<([f64; 3], f64)>> = (0..7)
            .map(|i| {
                (0..7)
                    .map(|j| {
                        let x = f64::from(i) * 1.1;
                        let y = f64::from(j) * 0.9;
                        let z = (x * 0.4).sin() + (y * 0.3).cos();
                        ([x, y, z], 1.0 + 0.2 * f64::from((i + j) % 3))
                    })
                    .collect()
            })
            .collect();
        let multi_knots = vec![0.0, 0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0, 1.0];
        let multi_id = multi_builder.nurbs((3, multi_knots.clone()), (3, multi_knots), &multi_rows);
        multi_builder.face(&multi_id, Sense::Forward, &[], false);
        let multi_ir = multi_builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(multi_surf)) =
            &multi_ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let multi_chart = Chart::Nurbs(NurbsChart::new(multi_surf, placed).expect("chart"));
        for along_u in [false, true] {
            let before_full = eval.work.slice().consumed();
            let full = if along_u {
                Column::across_with_bases_in_range(&eval, &multi_chart, 0.6, None, None).unwrap()
            } else {
                Column::new_with_bases_in_range(&eval, &multi_chart, 0.6, None, None).unwrap()
            };
            let charge_full = eval.work.slice().consumed() - before_full;
            let before_sub = eval.work.slice().consumed();
            let sub = if along_u {
                Column::across_with_bases_in_range(
                    &eval,
                    &multi_chart,
                    0.6,
                    None,
                    Some([0.52, 0.72]),
                )
                .unwrap()
            } else {
                Column::new_with_bases_in_range(&eval, &multi_chart, 0.6, None, Some([0.52, 0.72]))
                    .unwrap()
            };
            let charge_sub = eval.work.slice().consumed() - before_sub;
            assert_eq!(
                charge_full, charge_sub,
                "range restriction must keep exact charge"
            );
            let sub_iso = sub.isoline.as_ref().unwrap();
            assert!(sub_iso.pole_offset > 0);
            assert!(sub_iso.controls.len() < sub_iso.pole_count);
            for &s in &[0.52, 0.57, 0.62, 0.68, 0.72] {
                let want = full.partials(&eval, s).unwrap();
                let got = sub.partials(&eval, s).unwrap();
                assert_eq!(got.point.x.to_bits(), want.point.x.to_bits());
                assert_eq!(got.point.y.to_bits(), want.point.y.to_bits());
                assert_eq!(got.point.z.to_bits(), want.point.z.to_bits());
                assert_eq!(got.du.x.to_bits(), want.du.x.to_bits());
                assert_eq!(got.dv.z.to_bits(), want.dv.z.to_bits());
            }
            // Outside the restricted range falls back cleanly via chart.partials.
            let outside = sub.partials(&eval, 0.1).unwrap();
            let expected_outside = full.partials(&eval, 0.1).unwrap();
            assert!(rel_err(outside.point.x, expected_outside.point.x) <= 1.0e-12);
        }
    }

    #[test]
    fn second_partials_fast_matches_ir_eval_within_1e12_and_exact_work_charge() {
        use super::nurbs_surface_second_partials_fast_in_domain_with_hint;
        use crate::budget::PassAllowance;
        use crate::canonical::placement::Placement;
        use crate::canonical::surface::{Partials, SecondPartials};
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_core::convert::f64_from_index;
        use cadmpeg_ir::eval::nurbs_surface_second_partials;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let rel_vec = |got: Vector3, want: Vector3, scale: f64| {
            let diff = (got.x - want.x)
                .abs()
                .max((got.y - want.y).abs())
                .max((got.z - want.z).abs());
            diff / scale.max(1.0e-300)
        };
        let max_comp = |v: Vector3| v.x.abs().max(v.y.abs()).max(v.z.abs());

        let make_ir = |pu: usize, pv: usize, rational: bool| {
            let nu = pu + 2;
            let nv = pv + 2;
            let make_knots = |p: usize, n: usize| {
                let mut k = vec![0.0; p + 1];
                k.push(0.45);
                k.extend(std::iter::repeat_n(1.0, p + 1));
                assert_eq!(k.len(), n + p + 1);
                k
            };
            let u_knots = make_knots(pu, nu);
            let v_knots = make_knots(pv, nv);
            let rows: Vec<Vec<([f64; 3], f64)>> = (0..nu)
                .map(|i| {
                    (0..nv)
                        .map(|j| {
                            let fi = f64_from_index(i).unwrap();
                            let fj = f64_from_index(j).unwrap();
                            let w = if rational {
                                0.75 + 0.15 * f64_from_index((i + j) % 3).unwrap()
                            } else {
                                1.0
                            };
                            (
                                [
                                    10.0 + 1.3 * fi + 0.1 * fj * fj,
                                    -5.0 + 0.9 * fj + 0.07 * fi * fj,
                                    2.0 + 0.3 * (fi - fj).sin() + 0.05 * fi * fi,
                                ],
                                w,
                            )
                        })
                        .collect()
                })
                .collect();
            let mut builder = Builder::new();
            let patch = builder.nurbs(
                (u32::try_from(pu).unwrap(), u_knots),
                (u32::try_from(pv).unwrap(), v_knots),
                &rows,
            );
            builder.face(&patch, Sense::Forward, &[], false);
            builder.finish(BodyKind::Sheet)
        };

        let ctx = service_context();
        let placement = Placement::identity();
        let params = [
            (0.0, 0.0),
            (0.2, 0.3),
            (0.45, 0.7),
            (0.85, 0.15),
            (1.0, 1.0),
        ];

        for pu in 1..=5 {
            for pv in 1..=5 {
                if pu != pv && pu > 3 && pv > 3 {
                    continue;
                }
                for rational in [false, true] {
                    let ir = make_ir(pu, pv, rational);
                    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                        &ir.geometry.surfaces[0].geometry
                    else {
                        panic!("nurbs");
                    };
                    let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
                    let mut span_hint = None;
                    for &(u, v) in &params {
                        let fast_pass = PassAllowance::new(100_000);
                        let fast_slice = fast_pass.face_slice();
                        let fast_eval = Eval {
                            ctx: &ctx,
                            index: &index,
                            work: &fast_slice,
                        };
                        let exact_pass = PassAllowance::new(100_000);
                        let exact_slice = exact_pass.face_slice();
                        let exact_eval = Eval {
                            ctx: &ctx,
                            index: &index,
                            work: &exact_slice,
                        };
                        let fast = nurbs_surface_second_partials_fast_in_domain_with_hint(
                            &fast_eval,
                            surface,
                            u,
                            v,
                            placement,
                            &mut span_hint,
                        )
                        .unwrap()
                        .unwrap_or_else(|| {
                            panic!(
                                "fast path returned None pu={pu} pv={pv} rat={rational} ({u},{v}) rem={}",
                                fast_eval.work.remaining()
                            )
                        });
                        let exact = exact_eval
                            .work
                            .evaluate(exact_eval.ctx, |admission| {
                                nurbs_surface_second_partials(admission, surface, u, v)
                            })
                            .unwrap();
                        assert_eq!(
                            fast_pass.used(),
                            exact_pass.used(),
                            "work mismatch pu={pu} pv={pv} rat={rational} ({u},{v})"
                        );
                        let origin = Point3::new(0.0, 0.0, 0.0);
                        let p_scale = max_comp(exact.point.get().vector_from(origin));
                        assert!(
                            rel_vec(
                                fast.first.point.vector_from(exact.point.get()),
                                Vector3::new(0.0, 0.0, 0.0),
                                p_scale
                            ) <= 1.0e-12
                        );
                        assert!(
                            rel_vec(fast.first.du, exact.du.get(), max_comp(exact.du.get()))
                                <= 1.0e-12
                        );
                        assert!(
                            rel_vec(fast.first.dv, exact.dv.get(), max_comp(exact.dv.get()))
                                <= 1.0e-12
                        );
                        let s_scale = max_comp(exact.duu.get())
                            .max(max_comp(exact.duv.get()))
                            .max(max_comp(exact.dvv.get()));
                        for (g, w) in fast.second.into_iter().zip([
                            exact.duu.get(),
                            exact.duv.get(),
                            exact.dvv.get(),
                        ]) {
                            assert!(
                                rel_vec(g, w, s_scale) <= 1.0e-12,
                                "second partial mismatch pu={pu} pv={pv} rat={rational} ({u},{v}): {g:?} vs {w:?}"
                            );
                        }
                    }
                }
            }
        }
        // Sweep tight allowances to verify exact exhaustion parity.
        for rational in [false, true] {
            let ir = make_ir(3, 3, rational);
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
                &ir.geometry.surfaces[0].geometry
            else {
                panic!("nurbs");
            };
            let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
            for allowance in 0..=400 {
                let fast_pass = PassAllowance::new(allowance);
                let fast_slice = fast_pass.face_slice();
                let fast_eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &fast_slice,
                };
                let exact_pass = PassAllowance::new(allowance);
                let exact_slice = exact_pass.face_slice();
                let exact_eval = Eval {
                    ctx: &ctx,
                    index: &index,
                    work: &exact_slice,
                };
                let fast_res = nurbs_surface_second_partials_fast_in_domain_with_hint(
                    &fast_eval, surface, 0.31, 0.67, placement, &mut None,
                )
                .and_then(|opt| match opt {
                    Some(sp) => Ok(sp),
                    None => fast_eval
                        .work
                        .evaluate(fast_eval.ctx, |admission| {
                            nurbs_surface_second_partials(admission, surface, 0.31, 0.67)
                        })
                        .map(|local| SecondPartials {
                            first: Partials {
                                point: local.point.get(),
                                du: local.du.get(),
                                dv: local.dv.get(),
                            },
                            second: [local.duu.get(), local.duv.get(), local.dvv.get()],
                        }),
                });
                let exact_res = exact_eval.work.evaluate(exact_eval.ctx, |admission| {
                    nurbs_surface_second_partials(admission, surface, 0.31, 0.67)
                });
                assert_eq!(
                    fast_res.is_ok(),
                    exact_res.is_ok(),
                    "rat={rational} allow={allowance}"
                );
                assert_eq!(
                    fast_pass.used(),
                    exact_pass.used(),
                    "rat={rational} allow={allowance}"
                );
                assert_eq!(
                    fast_slice.slice().exhausted(),
                    exact_slice.slice().exhausted(),
                    "rat={rational} allow={allowance}"
                );
            }
        }
    }
}
