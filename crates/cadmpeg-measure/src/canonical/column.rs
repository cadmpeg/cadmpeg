// SPDX-License-Identifier: Apache-2.0
//! A chart reduced to its `v`-isoline at one `u`, or to its `u`-isoline at
//! one `v`, for inner integrals along the isoline.

use cadmpeg_ir::eval::differentiate_window_const;
use std::cell::{Cell, RefCell};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};

use super::surface::{Chart, Partials, SecondPartials};
use crate::cached_values::CanalColumn;
use crate::cached_values::Placement;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::report::PlacementClass;
use crate::tolerance::{ANALYTIC_INNER_ROUNDING_UNITS, DOMAIN_ROUNDOFF_RELATIVE};

// resource-cap: MAX_COLUMN_DEGREE = N
const MAX_COLUMN_DEGREE: usize = 15;

type Basis = [f64; MAX_COLUMN_DEGREE + 1];

enum ColumnCarrier<'a> {
    None,
    AnalyticTrig(f64, f64),
    Isoline(Box<Isoline<'a>>),
    Canal(Box<CanalColumn>),
}

pub(crate) struct Column<'a, 'ir> {
    chart: &'a Chart<'ir>,
    at: f64,
    along_u: bool,
    carrier: ColumnCarrier<'a>,
}

/// Contract short isolines without allocating a vector per quadrature node.
enum Controls {
    Pair([[f64; 4]; 2]),
    Inline { data: [[f64; 4]; 4], len: usize },
    Heap(Vec<[f64; 4]>),
}

impl Controls {
    #[inline]
    fn new_zeroed(count: usize) -> Self {
        if count <= 4 {
            Self::Inline {
                data: [[0.0; 4]; 4],
                len: count,
            }
        } else {
            let mut vec = Vec::with_capacity(count);
            vec.resize(count, [0.0; 4]);
            Self::Heap(vec)
        }
    }

    #[inline]
    fn as_mut_slice(&mut self) -> &mut [[f64; 4]] {
        match self {
            Self::Pair(data) => data.as_mut_slice(),
            Self::Inline { data, len } => &mut data[..*len],
            Self::Heap(vec) => vec.as_mut_slice(),
        }
    }
}

impl std::ops::Deref for Controls {
    type Target = [[f64; 4]];
    #[inline]
    fn deref(&self) -> &Self::Target {
        match self {
            Self::Pair(data) => data.as_slice(),
            Self::Inline { data, len } => &data[..*len],
            Self::Heap(vec) => vec.as_slice(),
        }
    }
}

struct Isoline<'a> {
    knots: &'a [f64],
    degree: usize,
    domain: [f64; 2],
    controls: Controls,
    across: Controls,
    pole_offset: usize,
    pole_count: usize,
    along_u: bool,
    kind: ControlKind,
    twice_across: Option<Vec<[f64; 4]>>,
    offset_distance: Option<f64>,
    periodic: bool,
    placement: &'a Placement,
    /// A weight below this has lost its digits to cancellation. Poles that cancel
    /// need no such check: the basis keeps their rounding error near one unit of
    /// the size of the patch, and an integral is judged by that size.
    weight_floor: f64,
    last_span: Cell<Option<usize>>,
    span_power: RefCell<Option<Box<SpanPower>>>,
    span_bases: Option<&'a [Option<SpanBasis>]>,
}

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
    #[cfg(test)]
    pub(crate) fn new(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, u: f64) -> Measure<Self> {
        Self::new_with_bases(eval, chart, u, None)
    }

    #[cfg(test)]
    pub(crate) fn new_with_bases(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        u: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
    ) -> Measure<Self> {
        Self::new_with_bases_in_range(eval, chart, u, span_bases, None)
    }

    #[inline]
    fn isoline(&self) -> Option<&Isoline<'a>> {
        match &self.carrier {
            ColumnCarrier::Isoline(isoline) => Some(isoline),
            _ => None,
        }
    }

    pub(crate) fn with_axis(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        along_u: bool,
        coord: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Self> {
        if along_u {
            Self::across_with_bases_in_range(eval, chart, coord, span_bases, range)
        } else {
            Self::new_with_bases_in_range(eval, chart, coord, span_bases, range)
        }
    }

    pub(crate) fn new_with_bases_in_range(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        u: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Self> {
        let carrier = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() || nurbs.column_offset.is_some() => {
                match Isoline::new(
                    eval,
                    nurbs.surface,
                    u,
                    nurbs.domain,
                    &nurbs.placement,
                    nurbs.column_offset,
                    IsolineSlice { span_bases, range },
                )? {
                    Some(isoline) => ColumnCarrier::Isoline(Box::new(isoline)),
                    None => ColumnCarrier::None,
                }
            }
            Chart::Canal(c) => ColumnCarrier::Canal(Box::new(c.column(eval, u)?)),
            Chart::Cylinder(_) | Chart::Cone(_) | Chart::Sphere(_) => {
                let (s, c) = u.sin_cos();
                ColumnCarrier::AnalyticTrig(s, c)
            }
            Chart::Torus(torus) => {
                let std_u = if torus.reversed {
                    u + std::f64::consts::PI
                } else {
                    u
                };
                let (s, c) = std_u.sin_cos();
                ColumnCarrier::AnalyticTrig(s, c)
            }
            _ => ColumnCarrier::None,
        };
        Ok(Self {
            chart,
            at: u,
            along_u: false,
            carrier,
        })
    }

    #[cfg(test)]
    pub(crate) fn across(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, v: f64) -> Measure<Self> {
        Self::across_with_bases(eval, chart, v, None)
    }

    #[cfg(test)]
    pub(crate) fn across_with_bases(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        v: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
    ) -> Measure<Self> {
        Self::across_with_bases_in_range(eval, chart, v, span_bases, None)
    }

    pub(crate) fn across_with_bases_in_range(
        eval: &Eval<'_, '_>,
        chart: &'a Chart<'ir>,
        v: f64,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Self> {
        let carrier = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() && nurbs.column_offset.is_none() => {
                match Isoline::across(
                    eval,
                    nurbs.surface,
                    v,
                    nurbs.domain,
                    &nurbs.placement,
                    span_bases,
                    range,
                )? {
                    Some(isoline) => ColumnCarrier::Isoline(Box::new(isoline)),
                    None => ColumnCarrier::None,
                }
            }
            _ => ColumnCarrier::None,
        };
        Ok(Self {
            chart,
            at: v,
            along_u: true,
            carrier,
        })
    }

    pub(crate) fn is_rational_nurbs(&self) -> bool {
        self.isoline().is_some_and(|iso| {
            iso.kind == ControlKind::Rational && iso.twice_across.is_none() && iso.degree <= 3
        })
    }

    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Partials> {
        self.sample::<true>(eval, s)
    }

    pub(crate) fn normal(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Vector3> {
        let partials = self.sample::<false>(eval, s)?;
        Ok(partials.du.cross(partials.dv))
    }

    pub(crate) fn sample_span_normals_norm<const K: usize>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
    ) -> Measure<Option<[f64; K]>> {
        self.sample_span(eval, xs, |power, rational, along_u| {
            power.sample_normals_norm(xs, rational, along_u)
        })
    }

    pub(crate) fn sample_span_partials_into(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64],
        out: &mut [Partials],
    ) -> Measure<bool> {
        let Some(isoline) = self.isoline() else {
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
        let power = isoline.ensure_span_power(&mut power_guard, span);
        if !power.usable {
            return Ok(false);
        }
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

    pub(crate) fn sample_span_orientation_flux<const K: usize>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
        origin: Point3,
    ) -> Measure<Option<[[f64; 4]; K]>> {
        self.sample_span(eval, xs, |power, rational, along_u| {
            power.sample_orientation_flux_batch(xs, rational, along_u, origin)
        })
    }

    fn sample_span<const K: usize, T>(
        &self,
        eval: &Eval<'_, '_>,
        xs: &[f64; K],
        sample: impl FnOnce(&SpanPower, bool, bool) -> Option<T>,
    ) -> Measure<Option<T>> {
        let Some(isoline) = self.isoline() else {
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
        let power = isoline.ensure_span_power(&mut power_guard, span);
        if !power.usable {
            return Ok(None);
        }
        let rational = isoline.kind == ControlKind::Rational;
        let Some(out) = sample(power, rational, isoline.along_u) else {
            return Ok(None);
        };
        drop(power_guard);
        eval.charge(batch_work)?;
        Ok(Some(out))
    }

    fn sample<const POINT: bool>(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Partials> {
        match (&self.carrier, self.chart) {
            (ColumnCarrier::Canal(column), Chart::Canal(canal)) => {
                return Ok(column.partials(canal, s));
            }
            (ColumnCarrier::Isoline(isoline), _) => {
                if let Some(partials) = isoline.partials::<POINT>(eval, s)? {
                    return Ok(partials);
                }
            }
            (ColumnCarrier::AnalyticTrig(sin_u, cos_u), _) => {
                return self
                    .chart
                    .closed_partials_with_u_trig(self.at, s, (*sin_u, *cos_u))
                    .ok_or_else(|| {
                        MeasureFailure::unavailable(
                            UnavailableReason::EvaluationNoValue,
                            None,
                            "the chart has no closed form".to_owned(),
                        )
                    });
            }
            _ => {}
        }
        if self.along_u {
            self.chart.partials(eval, s, self.at)
        } else {
            self.chart.partials(eval, self.at, s)
        }
    }

    pub(crate) fn polynomial(&self, [from, to]: [f64; 2]) -> Option<(usize, &[f64])> {
        let iso = self.isoline()?;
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

    pub(crate) fn affine(&self, eval: &Eval<'_, '_>) -> Measure<Option<AffineColumn<'_, '_>>> {
        let Some(isoline) = self.isoline() else {
            return Ok(None);
        };
        if isoline.degree != 1
            || isoline.twice_across.is_some()
            || isoline.offset_distance.is_some()
        {
            return Ok(None);
        }
        eval.charge(isoline.controls.len())?;
        Ok(Some(AffineColumn { isoline }))
    }
}

fn wrap_periodic(value: f64, periodic: bool, [low, high]: [f64; 2]) -> f64 {
    if periodic && !(low..=high).contains(&value) {
        low + (value - low).rem_euclid(high - low)
    } else {
        value
    }
}

#[inline]
fn in_domain(value: f64, [low, high]: [f64; 2]) -> Option<f64> {
    if (low..=high).contains(&value) {
        Some(value)
    } else {
        let slack = DOMAIN_ROUNDOFF_RELATIVE * (high - low).abs().max(1.0);
        if value < low && low - value <= slack {
            Some(low)
        } else if value > high && value - high <= slack {
            Some(high)
        } else {
            None
        }
    }
}

fn fill_span_partials_batch<const K: usize>(
    power: &SpanPower,
    xs: &[f64],
    out: &mut [Partials],
    rational: bool,
    along_u: bool,
) -> bool {
    let Ok(batch_xs): Result<&[f64; K], _> = xs.try_into() else {
        return false;
    };
    let Ok(batch_out): Result<&mut [Partials; K], _> = (&mut out[..K]).try_into() else {
        return false;
    };
    power.sample_partials_into(batch_xs, batch_out, rational, along_u)
}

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
    if periodic || count == 0 || count <= degree + 1 || !a.is_finite() || !b.is_finite() {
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

trait GridPole: Copy {
    const RATIONAL: bool;
    fn homogeneous(self) -> [f64; 4];
}

impl GridPole for FinitePoint3 {
    const RATIONAL: bool = false;

    #[inline]
    fn homogeneous(self) -> [f64; 4] {
        let p = self.get();
        [p.x, p.y, p.z, 1.0]
    }
}

impl GridPole for cadmpeg_ir::geometry::nurbs::WeightedPole3<FinitePoint3> {
    const RATIONAL: bool = true;

    #[inline]
    fn homogeneous(self) -> [f64; 4] {
        let w = self.weight.get();
        let p = self.point.get();
        [p.x * w, p.y * w, p.z * w, w]
    }
}

#[inline]
fn contract_fixed<const N: usize, P: GridPole>(
    poles: impl Fn(usize) -> P,
    values: &[f64],
    slopes: &[f64],
) -> ([f64; 4], [f64; 4], f64) {
    let h0 = poles(0).homogeneous();
    let (v0, s0) = (values[0], slopes[0]);
    let mut ctrl = [
        v0 * h0[0],
        v0 * h0[1],
        v0 * h0[2],
        if P::RATIONAL { v0 * h0[3] } else { 1.0 },
    ];
    let mut acr = [
        s0 * h0[0],
        s0 * h0[1],
        s0 * h0[2],
        if P::RATIONAL { s0 * h0[3] } else { 0.0 },
    ];
    let mut weight = if P::RATIONAL { h0[3].abs() } else { 0.0 };
    for r in 1..N {
        let h = poles(r).homogeneous();
        let (v, s) = (values[r], slopes[r]);
        ctrl[0] += v * h[0];
        ctrl[1] += v * h[1];
        ctrl[2] += v * h[2];
        acr[0] += s * h[0];
        acr[1] += s * h[1];
        acr[2] += s * h[2];
        if P::RATIONAL {
            ctrl[3] += v * h[3];
            acr[3] += s * h[3];
            weight = weight.max(h[3].abs());
        }
    }
    (ctrl, acr, weight)
}

#[inline]
fn contract_slice_pair<P: GridPole>(
    poles: impl Fn(usize) -> P,
    len: usize,
    values: &[f64],
    slopes: &[f64],
) -> ([f64; 4], [f64; 4], f64) {
    match len {
        2 => contract_fixed::<2, P>(poles, values, slopes),
        3 => contract_fixed::<3, P>(poles, values, slopes),
        4 => contract_fixed::<4, P>(poles, values, slopes),
        5 => contract_fixed::<5, P>(poles, values, slopes),
        _ => {
            let mut ctrl = if P::RATIONAL {
                [0.0; 4]
            } else {
                [0.0, 0.0, 0.0, 1.0]
            };
            let mut acr = [0.0; 4];
            let mut weight = 0.0_f64;
            for r in 0..len {
                let h = poles(r).homogeneous();
                let (v, s) = (values[r], slopes[r]);
                for lane in 0..3 {
                    ctrl[lane] += v * h[lane];
                    acr[lane] += s * h[lane];
                }
                if P::RATIONAL {
                    ctrl[3] += v * h[3];
                    acr[3] += s * h[3];
                    weight = weight.max(h[3].abs());
                }
            }
            (ctrl, acr, weight)
        }
    }
}

fn contract_columns<P: GridPole>(
    active_rows: &[Vec<P>],
    j_lo: usize,
    (values, slopes, curvatures): (&[f64], &[f64], Option<&[f64]>),
    ctrl_out: &mut [[f64; 4]],
    across_out: &mut [[f64; 4]],
    twice_across: Option<&mut Vec<[f64; 4]>>,
) -> f64 {
    let mut largest_weight = 0.0_f64;
    if let (Some(twice_across), Some(curvatures)) = (twice_across, curvatures) {
        for (idx, (dst_c, dst_a)) in ctrl_out.iter_mut().zip(across_out.iter_mut()).enumerate() {
            let j = j_lo + idx;
            let mut control = [0.0; 4];
            let mut partial = [0.0; 4];
            let mut second = [0.0; 4];
            for (r, row) in active_rows.iter().enumerate() {
                let h = row[j].homogeneous();
                let (val, slp, crv) = (values[r], slopes[r], curvatures[r]);
                for lane in 0..4 {
                    control[lane] += val * h[lane];
                    partial[lane] += slp * h[lane];
                    second[lane] += crv * h[lane];
                }
                if P::RATIONAL {
                    largest_weight = largest_weight.max(h[3].abs());
                }
            }
            *dst_c = control;
            *dst_a = partial;
            twice_across.push(second);
        }
        return largest_weight;
    }
    let len = active_rows.len();
    for (idx, (dst_c, dst_a)) in ctrl_out.iter_mut().zip(across_out.iter_mut()).enumerate() {
        let j = j_lo + idx;
        let weight;
        (*dst_c, *dst_a, weight) = contract_slice_pair(|r| active_rows[r][j], len, values, slopes);
        largest_weight = largest_weight.max(weight);
    }
    largest_weight
}

fn contract_rows<P: GridPole>(
    active_rows: &[Vec<P>],
    v_start: usize,
    span: usize,
    values: &[f64],
    slopes: &[f64],
    ctrl_out: &mut [[f64; 4]],
    across_out: &mut [[f64; 4]],
) -> Option<f64> {
    let mut largest_weight = 0.0_f64;
    for ((dst_c, dst_a), row) in ctrl_out
        .iter_mut()
        .zip(across_out.iter_mut())
        .zip(active_rows)
    {
        let slice = row.get(v_start..=span)?;
        let weight;
        (*dst_c, *dst_a, weight) = contract_slice_pair(|r| slice[r], slice.len(), values, slopes);
        largest_weight = largest_weight.max(weight);
    }
    Some(largest_weight)
}

#[inline]
fn project_homogeneous_partials(
    point: [f64; 4],
    along: [f64; 4],
    across: [f64; 4],
    along_u: bool,
) -> Option<(Point3, Vector3, Vector3)> {
    let weight = point[3];
    if !(weight.is_finite() && weight != 0.0) {
        return None;
    }
    let at = Point3::new(point[0] / weight, point[1] / weight, point[2] / weight);
    let derivative = |lanes: [f64; 4]| {
        Vector3::new(
            (lanes[0] - at.x * lanes[3]) / weight,
            (lanes[1] - at.y * lanes[3]) / weight,
            (lanes[2] - at.z * lanes[3]) / weight,
        )
    };
    let (du, dv) = if along_u {
        (derivative(along), derivative(across))
    } else {
        (derivative(across), derivative(along))
    };
    Some((at, du, dv))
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

    #[inline]
    fn ensure_span_power<'p>(
        &self,
        slot: &'p mut Option<Box<SpanPower>>,
        span: usize,
    ) -> &'p SpanPower {
        let power = slot.get_or_insert_with(|| Box::new(SpanPower::new(self, span)));
        if power.span != span {
            **power = SpanPower::new(self, span);
        }
        power
    }

    #[inline]
    fn new(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        u: f64,
        [[u0, u1], v]: [[f64; 2]; 2],
        placement: &'a Placement,
        offset_distance: Option<f64>,
        slice: IsolineSlice<'a>,
    ) -> Measure<Option<Self>> {
        let IsolineSlice { span_bases, range } = slice;
        let u = wrap_periodic(u, surface.u_periodic(), [u0, u1]);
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
        let curvatures = if offset_distance.is_some() {
            let mut curvatures: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
            if !second_basis(u_knots, u_degree, span, u, &mut curvatures) {
                return Ok(None);
            }
            Some(curvatures)
        } else {
            None
        };
        let (j_lo, j_hi) = contracted_pole_range(
            surface.v_knots().as_slice(),
            v_degree,
            v_count,
            v,
            surface.v_periodic(),
            range,
        );
        let span_len = j_hi - j_lo + 1;
        let work = span_len
            .checked_add(u_degree + 1)
            .and_then(|n| n.checked_mul(u_degree + 1))
            .and_then(|n| n.checked_mul(if offset_distance.is_some() { 3 } else { 1 }))
            .ok_or_else(|| eval.work.exhaustion())?;
        eval.charge(work)?;
        let u_start = span - u_degree;
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        let accept =
            cadmpeg_ir::eval::nurbs_acceptance_for(u_degree, v_degree).unwrap_or(f64::INFINITY);
        if span_len == 2 && offset_distance.is_none() {
            let mut ctrl = [[0.0; 4]; 2];
            let mut acr = [[0.0; 4]; 2];
            let largest_weight = match surface.pole_grid() {
                NurbsPoleGrid::Polynomial { rows } => match rows.get(u_start..=span) {
                    Some(active_rows) if active_rows.iter().all(|row| row.len() >= v_count) => {
                        Some(contract_columns(
                            active_rows,
                            j_lo,
                            (&values, &slopes, None),
                            &mut ctrl,
                            &mut acr,
                            None,
                        ))
                    }
                    _ => None,
                },
                NurbsPoleGrid::Rational { rows } => match rows.get(u_start..=span) {
                    Some(active_rows) if active_rows.iter().all(|row| row.len() >= v_count) => {
                        Some(contract_columns(
                            active_rows,
                            j_lo,
                            (&values, &slopes, None),
                            &mut ctrl,
                            &mut acr,
                            None,
                        ))
                    }
                    _ => None,
                },
            };
            let Some(largest_weight) = largest_weight else {
                return Ok(None);
            };
            let controls = Controls::Pair(ctrl);
            let across = Controls::Pair(acr);
            let kind = ControlKind::new(rational, v_degree, &controls);
            return Ok(Some(Self {
                knots: surface.v_knots().as_slice(),
                degree: v_degree,
                domain: v,
                controls,
                across,
                pole_offset: j_lo,
                pole_count: v_count,
                along_u: false,
                kind,
                twice_across: None,
                offset_distance: None,
                periodic: surface.v_periodic(),
                placement,
                weight_floor: accept * largest_weight,
                last_span: Cell::new(None),
                span_power: RefCell::new(None),
                span_bases,
            }));
        }
        let mut controls = Controls::new_zeroed(span_len);
        let mut across = Controls::new_zeroed(span_len);
        let mut twice_across = offset_distance.map(|_| Vec::with_capacity(span_len));
        let ctrl_out = controls.as_mut_slice();
        let across_out = across.as_mut_slice();
        let curv_slice = curvatures
            .as_ref()
            .map(<[f64; MAX_COLUMN_DEGREE + 1]>::as_slice);
        let largest_weight = match surface.pole_grid() {
            NurbsPoleGrid::Polynomial { rows } => {
                let Some(active_rows) = rows.get(u_start..=span) else {
                    return Ok(None);
                };
                if active_rows.iter().any(|row| row.len() < v_count) {
                    return Ok(None);
                }
                contract_columns(
                    active_rows,
                    j_lo,
                    (&values, &slopes, curv_slice),
                    ctrl_out,
                    across_out,
                    twice_across.as_mut(),
                )
            }
            NurbsPoleGrid::Rational { rows } => {
                let Some(active_rows) = rows.get(u_start..=span) else {
                    return Ok(None);
                };
                if active_rows.iter().any(|row| row.len() < v_count) {
                    return Ok(None);
                }
                contract_columns(
                    active_rows,
                    j_lo,
                    (&values, &slopes, curv_slice),
                    ctrl_out,
                    across_out,
                    twice_across.as_mut(),
                )
            }
        };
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
            weight_floor: accept * largest_weight,
            last_span: Cell::new(None),
            span_power: RefCell::new(None),
            span_bases,
        }))
    }

    #[inline]
    fn across(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        v: f64,
        [u, [v0, v1]]: [[f64; 2]; 2],
        placement: &'a Placement,
        span_bases: Option<&'a [Option<SpanBasis>]>,
        range: Option<[f64; 2]>,
    ) -> Measure<Option<Self>> {
        let v = wrap_periodic(v, surface.v_periodic(), [v0, v1]);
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
        let (i_lo, i_hi) = contracted_pole_range(
            surface.u_knots().as_slice(),
            u_degree,
            u_count,
            u,
            surface.u_periodic(),
            range,
        );
        let span_len = i_hi - i_lo + 1;
        let work = span_len
            .checked_add(v_degree + 1)
            .and_then(|n| n.checked_mul(v_degree + 1))
            .ok_or_else(|| eval.work.exhaustion())?;
        eval.charge(work)?;
        let mut controls = Controls::new_zeroed(span_len);
        let mut across = Controls::new_zeroed(span_len);
        let v_start = span - v_degree;
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        let ctrl_out = controls.as_mut_slice();
        let across_out = across.as_mut_slice();
        let accept =
            cadmpeg_ir::eval::nurbs_acceptance_for(u_degree, v_degree).unwrap_or(f64::INFINITY);
        let largest_weight = match surface.pole_grid() {
            NurbsPoleGrid::Rational { rows } => {
                let Some(active_rows) = rows.get(i_lo..=i_hi) else {
                    return Ok(None);
                };
                let Some(weight) = contract_rows(
                    active_rows,
                    v_start,
                    span,
                    &values,
                    &slopes,
                    ctrl_out,
                    across_out,
                ) else {
                    return Ok(None);
                };
                weight
            }
            NurbsPoleGrid::Polynomial { rows } => {
                let Some(active_rows) = rows.get(i_lo..=i_hi) else {
                    return Ok(None);
                };
                let Some(weight) = contract_rows(
                    active_rows,
                    v_start,
                    span,
                    &values,
                    &slopes,
                    ctrl_out,
                    across_out,
                ) else {
                    return Ok(None);
                };
                weight
            }
        };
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
            weight_floor: accept * largest_weight,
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

    fn span_partials<const POINT: bool>(
        &self,
        eval: &Eval<'_, '_>,
        span: usize,
        s: f64,
    ) -> Measure<Option<Partials>> {
        let mut power_guard = self.span_power.borrow_mut();
        let power = self.ensure_span_power(&mut power_guard, span);
        if !power.usable {
            return Ok(None);
        }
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

    fn partials<const POINT: bool>(
        &self,
        eval: &Eval<'_, '_>,
        s: f64,
    ) -> Measure<Option<Partials>> {
        let [v0, v1] = self.domain;
        let s = wrap_periodic(s, self.periodic, [v0, v1]);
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
                if !(at.is_finite() && along_v.is_finite() && across_v.is_finite()) {
                    return Ok(None);
                }
                let (du, dv) = if self.along_u {
                    (along_v, across_v)
                } else {
                    (across_v, along_v)
                };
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
            let Some((at, du, dv)) =
                project_homogeneous_partials(point, along, across, self.along_u)
            else {
                return Ok(None);
            };
            if !(at.is_finite()
                && du.is_finite()
                && dv.is_finite()
                && point[3].abs() >= self.weight_floor)
            {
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
        let Some((mut at, mut du, mut dv)) =
            project_homogeneous_partials(point, along, across, self.along_u)
        else {
            return Ok(None);
        };
        if !(at.is_finite()
            && du.is_finite()
            && dv.is_finite()
            && weight.abs() >= self.weight_floor)
        {
            return Ok(None);
        }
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

#[derive(Clone, Copy)]
struct SpanPower {
    span: usize,
    degree: usize,
    usable: bool,
    low: f64,
    scale: f64,
    reference: [f64; 3],
    point: [[f64; 4]; 4],
    along: [[f64; 4]; 3],
    across: [[f64; 4]; 4],
    weight_floor: f64,
}

const SPAN_POWER_COEFFICIENT_LIMIT: f64 = 65_536.0;

const SPAN_POWER_RANGE: [f64; 2] = [
    f64::from_bits((1023 - 500) << 52),
    f64::from_bits((1023 + 500) << 52),
];

pub(crate) type SpanBasis = [[f64; 4]; 4];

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

type SpanKnots = [u64; 7];

type SpanBasisSlot = Option<(SpanKnots, Option<SpanBasis>)>;

const SPAN_BASIS_SLOTS: usize = 64;

thread_local! {
    static SPAN_BASES: RefCell<[SpanBasisSlot; SPAN_BASIS_SLOTS]> =
        const { RefCell::new([None; SPAN_BASIS_SLOTS]) };
}

#[inline]
fn bezier_span_basis(knots: &[f64], degree: usize, span: usize) -> Option<SpanBasis> {
    let in_range = |value: f64| {
        value == 0.0 || (SPAN_POWER_RANGE[0]..=SPAN_POWER_RANGE[1]).contains(&value.abs())
    };
    let (low, high) = (*knots.get(span)?, *knots.get(span + 1)?);
    let width = high - low;
    if !(low.is_finite()
        && high.is_finite()
        && in_range(low)
        && in_range(high)
        && width > 0.0
        && in_range(width))
    {
        return None;
    }
    match degree {
        1 => {
            if span + 1 >= knots.len() {
                return None;
            }
            Some([
                [1.0, -1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0; 4],
                [0.0; 4],
            ])
        }
        2 => {
            let local = knots.get(span.checked_sub(1)?..=span + 2)?;
            if local[0] == local[1] && local[2] == local[3] {
                Some([
                    [1.0, -2.0, 1.0, 0.0],
                    [0.0, 2.0, -2.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0; 4],
                ])
            } else {
                None
            }
        }
        3 => {
            let local = knots.get(span.checked_sub(2)?..=span + 3)?;
            if local[0] == local[1]
                && local[1] == local[2]
                && local[3] == local[4]
                && local[4] == local[5]
            {
                Some([
                    [1.0, -3.0, 3.0, -1.0],
                    [0.0, 3.0, -6.0, 3.0],
                    [0.0, 0.0, 3.0, -3.0],
                    [0.0, 0.0, 0.0, 1.0],
                ])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn span_basis(knots: &[f64], degree: usize, span: usize) -> Option<SpanBasis> {
    if degree > 3 {
        return None;
    }
    if let Some(basis) = bezier_span_basis(knots, degree, span) {
        return Some(basis);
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
            let (right, left) = (fraction(span + r + 1), fraction(span + 1 - j + r));
            let mut next = saved;
            for power in 0..=j {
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
            degree: 0,
            usable: false,
            low: 0.0,
            scale: 0.0,
            reference: [0.0; 3],
            point: [[0.0; 4]; 4],
            along: [[0.0; 4]; 3],
            across: [[0.0; 4]; 4],
            weight_floor: 0.0,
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
        let degree = *degree;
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
        let ctrl_slice = controls.get(base..=base + degree)?;
        let across_slice = across.get(base..=base + degree)?;
        let start = ctrl_slice[0];
        let reference = if rational {
            let weight = start[3];
            if !weight.is_normal() {
                return None;
            }
            [start[0] / weight, start[1] / weight, start[2] / weight]
        } else {
            [start[0], start[1], start[2]]
        };
        let [rx, ry, rz] = reference;
        let mut point = [[0.0; 4]; 4];
        let mut partial = [[0.0; 4]; 4];
        if rational {
            let less_ref =
                |l: [f64; 4]| [l[0] - l[3] * rx, l[1] - l[3] * ry, l[2] - l[3] * rz, l[3]];
            match degree {
                1 => {
                    let (c0, c1) = (less_ref(ctrl_slice[0]), less_ref(ctrl_slice[1]));
                    let (a0, a1) = (less_ref(across_slice[0]), less_ref(across_slice[1]));
                    let (b0, b1) = (basis[0], basis[1]);
                    for lane in 0..4 {
                        point[0][lane] = b0[0] * c0[lane] + b1[0] * c1[lane];
                        point[1][lane] = b0[1] * c0[lane] + b1[1] * c1[lane];
                        partial[0][lane] = b0[0] * a0[lane] + b1[0] * a1[lane];
                        partial[1][lane] = b0[1] * a0[lane] + b1[1] * a1[lane];
                    }
                }
                2 => {
                    let (c0, c1, c2) = (
                        less_ref(ctrl_slice[0]),
                        less_ref(ctrl_slice[1]),
                        less_ref(ctrl_slice[2]),
                    );
                    let (a0, a1, a2) = (
                        less_ref(across_slice[0]),
                        less_ref(across_slice[1]),
                        less_ref(across_slice[2]),
                    );
                    let (b0, b1, b2) = (basis[0], basis[1], basis[2]);
                    for power in 0..3 {
                        for lane in 0..4 {
                            point[power][lane] = (b0[power] * c0[lane] + b1[power] * c1[lane])
                                + b2[power] * c2[lane];
                            partial[power][lane] = (b0[power] * a0[lane] + b1[power] * a1[lane])
                                + b2[power] * a2[lane];
                        }
                    }
                }
                3 => {
                    let (c0, c1, c2, c3) = (
                        less_ref(ctrl_slice[0]),
                        less_ref(ctrl_slice[1]),
                        less_ref(ctrl_slice[2]),
                        less_ref(ctrl_slice[3]),
                    );
                    let (a0, a1, a2, a3) = (
                        less_ref(across_slice[0]),
                        less_ref(across_slice[1]),
                        less_ref(across_slice[2]),
                        less_ref(across_slice[3]),
                    );
                    let (b0, b1, b2, b3) = (basis[0], basis[1], basis[2], basis[3]);
                    for power in 0..4 {
                        for lane in 0..4 {
                            point[power][lane] = ((b0[power] * c0[lane] + b1[power] * c1[lane])
                                + b2[power] * c2[lane])
                                + b3[power] * c3[lane];
                            partial[power][lane] = ((b0[power] * a0[lane] + b1[power] * a1[lane])
                                + b2[power] * a2[lane])
                                + b3[power] * a3[lane];
                        }
                    }
                }
                _ => return None,
            }
        } else {
            match degree {
                1 => {
                    let c1 = ctrl_slice[1];
                    let (a0, a1) = (across_slice[0], across_slice[1]);
                    let d1 = [c1[0] - rx, c1[1] - ry, c1[2] - rz];
                    let (b0, b1) = (basis[0], basis[1]);
                    for lane in 0..3 {
                        point[0][lane] = b1[0] * d1[lane];
                        point[1][lane] = b1[1] * d1[lane];
                        partial[0][lane] = b0[0] * a0[lane] + b1[0] * a1[lane];
                        partial[1][lane] = b0[1] * a0[lane] + b1[1] * a1[lane];
                    }
                }
                2 => {
                    let (c1, c2) = (ctrl_slice[1], ctrl_slice[2]);
                    let (a0, a1, a2) = (across_slice[0], across_slice[1], across_slice[2]);
                    let (d1, d2) = (
                        [c1[0] - rx, c1[1] - ry, c1[2] - rz],
                        [c2[0] - rx, c2[1] - ry, c2[2] - rz],
                    );
                    let (b0, b1, b2) = (basis[0], basis[1], basis[2]);
                    for power in 0..3 {
                        for lane in 0..3 {
                            point[power][lane] = b1[power] * d1[lane] + b2[power] * d2[lane];
                            partial[power][lane] = (b0[power] * a0[lane] + b1[power] * a1[lane])
                                + b2[power] * a2[lane];
                        }
                    }
                }
                3 => {
                    let (c1, c2, c3) = (ctrl_slice[1], ctrl_slice[2], ctrl_slice[3]);
                    let (a0, a1, a2, a3) = (
                        across_slice[0],
                        across_slice[1],
                        across_slice[2],
                        across_slice[3],
                    );
                    let (d1, d2, d3) = (
                        [c1[0] - rx, c1[1] - ry, c1[2] - rz],
                        [c2[0] - rx, c2[1] - ry, c2[2] - rz],
                        [c3[0] - rx, c3[1] - ry, c3[2] - rz],
                    );
                    let (b0, b1, b2, b3) = (basis[0], basis[1], basis[2], basis[3]);
                    for power in 0..4 {
                        for lane in 0..3 {
                            point[power][lane] = (b1[power] * d1[lane] + b2[power] * d2[lane])
                                + b3[power] * d3[lane];
                            partial[power][lane] = ((b0[power] * a0[lane] + b1[power] * a1[lane])
                                + b2[power] * a2[lane])
                                + b3[power] * a3[lane];
                        }
                    }
                }
                _ => return None,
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
        let orders = [scale, 2.0 * scale, 3.0 * scale];
        let mut along = [[0.0; 4]; 3];
        if rational {
            for power in 0..degree {
                let order = orders[power];
                for lane in 0..4 {
                    along[power][lane] = order * point[power + 1][lane];
                }
            }
        } else {
            for power in 0..degree {
                let order = orders[power];
                along[power][0] = order * point[power + 1][0];
                along[power][1] = order * point[power + 1][1];
                along[power][2] = order * point[power + 1][2];
            }
        }
        let placed = placement.point(Point3::new(rx, ry, rz));
        let mut finite = placed.is_finite();
        for row in point.iter().take(degree + 1) {
            for &value in row {
                finite &= value.is_finite();
            }
        }
        for row in partial.iter().take(degree + 1) {
            for &value in row {
                finite &= value.is_finite();
            }
        }
        for row in along.iter().take(degree) {
            for &value in row {
                finite &= value.is_finite();
            }
        }
        finite.then_some(Self {
            span,
            degree,
            usable: true,
            low,
            scale,
            reference: [placed.x, placed.y, placed.z],
            point,
            along,
            across: partial,
            weight_floor: isoline.weight_floor,
        })
    }

    #[inline]
    fn sample(
        &self,
        s: f64,
        rational: bool,
        need_point: bool,
    ) -> Option<(Point3, Vector3, Vector3)> {
        let tau = (s - self.low) * self.scale;
        let pts = &self.point;
        let alg = &self.along;
        let acr = &self.across;
        let [x, y, z] = self.reference;
        let horner_deg = |coeff: &[[f64; 4]; 4], lane: usize| match self.degree {
            1 => coeff[1][lane] * tau + coeff[0][lane],
            2 => (coeff[2][lane] * tau + coeff[1][lane]) * tau + coeff[0][lane],
            _ => {
                ((coeff[3][lane] * tau + coeff[2][lane]) * tau + coeff[1][lane]) * tau
                    + coeff[0][lane]
            }
        };
        let slope_deg = |lane: usize| match self.degree {
            1 => alg[0][lane],
            2 => alg[1][lane] * tau + alg[0][lane],
            _ => (alg[2][lane] * tau + alg[1][lane]) * tau + alg[0][lane],
        };
        if !rational {
            let point = if need_point {
                Point3::new(
                    x + horner_deg(pts, 0),
                    y + horner_deg(pts, 1),
                    z + horner_deg(pts, 2),
                )
            } else {
                Point3::new(x, y, z)
            };
            let along = Vector3::new(slope_deg(0), slope_deg(1), slope_deg(2));
            let across = Vector3::new(horner_deg(acr, 0), horner_deg(acr, 1), horner_deg(acr, 2));
            return (point.is_finite() && along.is_finite() && across.is_finite())
                .then_some((point, along, across));
        }
        let weight = horner_deg(pts, 3);
        if !self.holds_weight(weight) {
            return None;
        }
        let inverse = 1.0 / weight;
        let offset = [0, 1, 2].map(|lane| horner_deg(pts, lane) * inverse);
        let derivative = |lanes: [f64; 4]| {
            Vector3::new(
                (lanes[0] - offset[0] * lanes[3]) * inverse,
                (lanes[1] - offset[1] * lanes[3]) * inverse,
                (lanes[2] - offset[2] * lanes[3]) * inverse,
            )
        };
        let along = derivative([0, 1, 2, 3].map(slope_deg));
        let across = derivative([0, 1, 2, 3].map(|lane| horner_deg(acr, lane)));
        let point = Point3::new(x + offset[0], y + offset[1], z + offset[2]);
        (point.is_finite() && along.is_finite() && across.is_finite())
            .then_some((point, along, across))
    }

    #[inline]
    fn holds_weight(&self, weight: f64) -> bool {
        weight.is_finite() && weight != 0.0 && weight.abs() >= self.weight_floor
    }

    /// Evaluate point, along-isoline partial, and across-isoline partial
    /// across `K` nodes in this span, invoking `emit(i, point, along, across)`
    /// without materializing intermediate `[Point3; K]`/`[Vector3; K]` arrays
    /// (strict IEEE-754 binary64 arithmetic, no FMA, bit-identical to
    /// [`Self::sample`]).
    #[inline]
    fn sample_batch_each<const K: usize>(
        &self,
        xs: &[f64; K],
        rational: bool,
        need_point: bool,
        mut emit: impl FnMut(usize, Point3, Vector3, Vector3),
    ) -> Option<()> {
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.low) * self.scale;
        }
        let degree = self.degree;
        let horner_lane = |coefficients: &[[f64; 4]; 4], lane: usize| -> [f64; K] {
            eval_horner_batch(coefficients, lane, degree, &tau)
        };
        let slope_lane =
            |lane: usize| -> [f64; K] { eval_slope_batch(&self.along, lane, degree, &tau) };
        let [rx, ry, rz] = self.reference;
        if !rational {
            let ax = slope_lane(0);
            let ay = slope_lane(1);
            let az = slope_lane(2);
            let cx = horner_lane(&self.across, 0);
            let cy = horner_lane(&self.across, 1);
            let cz = horner_lane(&self.across, 2);
            if need_point {
                let px = horner_lane(&self.point, 0);
                let py = horner_lane(&self.point, 1);
                let pz = horner_lane(&self.point, 2);
                for i in 0..K {
                    let point = Point3::new(rx + px[i], ry + py[i], rz + pz[i]);
                    let along = Vector3::new(ax[i], ay[i], az[i]);
                    let across = Vector3::new(cx[i], cy[i], cz[i]);
                    if !(point.is_finite() && along.is_finite() && across.is_finite()) {
                        return None;
                    }
                    emit(i, point, along, across);
                }
            } else {
                let ref_pt = Point3::new(rx, ry, rz);
                for i in 0..K {
                    let along = Vector3::new(ax[i], ay[i], az[i]);
                    let across = Vector3::new(cx[i], cy[i], cz[i]);
                    if !(ref_pt.is_finite() && along.is_finite() && across.is_finite()) {
                        return None;
                    }
                    emit(i, ref_pt, along, across);
                }
            }
            return Some(());
        }
        let pw = horner_lane(&self.point, 3);
        let mut inv_w = [0.0; K];
        for i in 0..K {
            if !self.holds_weight(pw[i]) {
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
            let point = if need_point {
                let point = Point3::new(rx + ox, ry + oy, rz + oz);
                if !point.is_finite() {
                    return None;
                }
                point
            } else {
                Point3::new(0.0, 0.0, 0.0)
            };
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
            emit(i, point, along, across);
        }
        Some(())
    }

    #[cfg(test)]
    #[inline]
    fn sample_batch<const K: usize>(
        &self,
        xs: &[f64; K],
        rational: bool,
        need_point: bool,
    ) -> Option<([Point3; K], [Vector3; K], [Vector3; K])> {
        let mut points = [Point3::new(0.0, 0.0, 0.0); K];
        let mut alongs = [Vector3::new(0.0, 0.0, 0.0); K];
        let mut acrosses = [Vector3::new(0.0, 0.0, 0.0); K];
        self.sample_batch_each(xs, rational, need_point, |i, pt, al, ac| {
            points[i] = pt;
            alongs[i] = al;
            acrosses[i] = ac;
        })?;
        Some((points, alongs, acrosses))
    }

    #[inline]
    fn sample_partials_into<const K: usize>(
        &self,
        xs: &[f64; K],
        out: &mut [Partials; K],
        rational: bool,
        along_u: bool,
    ) -> bool {
        self.sample_batch_each(xs, rational, true, |i, point, along, across| {
            let (du, dv) = if along_u {
                (along, across)
            } else {
                (across, along)
            };
            out[i] = Partials { point, du, dv };
        })
        .is_some()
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
        let mut out = [[0.0; 4]; K];
        self.sample_batch_each(xs, rational, true, |i, point, along, across| {
            let (du, dv) = if along_u {
                (along, across)
            } else {
                (across, along)
            };
            let normal = du.cross(dv);
            let d = point.vector_from(origin);
            out[i] = [d.dot(normal) / 3.0, normal.x, normal.y, normal.z];
        })?;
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
        _along_u: bool,
    ) -> Option<[f64; K]> {
        let mut out = [0.0; K];
        let mut finite_ok = true;
        self.sample_batch_each(xs, rational, false, |i, _, along, across| {
            let norm = fast_cross_norm(along, across).unwrap_or_else(|| along.cross(across).norm());
            finite_ok &= norm.is_finite();
            out[i] = norm;
        })?;
        finite_ok.then_some(out)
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

pub(crate) struct AffineColumn<'a, 'b> {
    isoline: &'b Isoline<'a>,
}

struct AffineSpan {
    point: Point3,
    rise: Vector3,
    across: Vector3,
    turn: Vector3,
    along: Vector3,
    along_u: bool,
    normal_scale: f64,
    point_scale: f64,
}

impl AffineColumn<'_, '_> {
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
            if span.turn.x == 0.0 && span.turn.y == 0.0 && span.turn.z == 0.0 {
                let start = if span.along_u {
                    span.along.cross(span.across)
                } else {
                    span.across.cross(span.along)
                };
                let r0 = start.norm();
                let s = r0 + r0;
                if !s.is_normal() {
                    return None;
                }
                return Some(([0.5 * s], [span.normal_scale]));
            }
            let (start, increment) = span.normal();
            let a = start + increment.scale(first);
            let b = start + increment.scale(last);
            let mean = mean_length(a, b)?;
            Some(([mean], [span.normal_scale]))
        })?;
        Some((value, error))
    }

    pub(crate) fn orientation(
        &self,
        from: f64,
        to: f64,
        origin: Point3,
    ) -> Option<([f64; 4], [f64; 4])> {
        self.integrate(from, to, |span, first, last| {
            let mid = first.midpoint(last);
            let (point, n) = if span.turn.x == 0.0 && span.turn.y == 0.0 && span.turn.z == 0.0 {
                let n = if span.along_u {
                    span.along.cross(span.across)
                } else {
                    span.across.cross(span.along)
                };
                (span.point.translated(span.rise, mid), n)
            } else {
                let partials = span.partials(mid);
                (partials.point, partials.du.cross(partials.dv))
            };
            let d = point.vector_from(origin);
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
    #[inline]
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
        let (point, rise, across_at, turn, pw_ratio) = if weight == 1.0 && partial_weight == 0.0 {
            (
                Point3::new(control[0], control[1], control[2]),
                Vector3::new(
                    next[0] - control[0],
                    next[1] - control[1],
                    next[2] - control[2],
                ),
                Vector3::new(near[0], near[1], near[2]),
                Vector3::new(far[0] - near[0], far[1] - near[1], far[2] - near[2]),
                0.0,
            )
        } else {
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
            (
                point,
                rise,
                across_at,
                turn,
                (partial_weight / weight).abs(),
            )
        };
        let along = if wide == 1.0 {
            rise
        } else {
            Vector3::new(rise.x / wide, rise.y / wide, rise.z / wide)
        };
        let placed = isoline.placement;
        let local = point.x.abs() + point.y.abs() + point.z.abs() + l1(rise);
        let derivative = l1(across_at) + l1(turn) + local * pw_ratio;
        let span = if placed.class == PlacementClass::Identity {
            let normal_scale = 3.0 * l1(along) * derivative;
            if !(normal_scale.is_normal()
                && point.is_finite()
                && rise.is_finite()
                && across_at.is_finite()
                && turn.is_finite()
                && along.is_finite())
            {
                return None;
            }
            let point = Point3::new(point.x + 0.0, point.y + 0.0, point.z + 0.0);
            let point_scale = point.x.abs() + point.y.abs() + point.z.abs() + 3.0 * local;
            let placed_rise = Vector3::new(rise.x + 0.0, rise.y + 0.0, rise.z + 0.0);
            let placed_along = if wide == 1.0 {
                placed_rise
            } else {
                Vector3::new(along.x + 0.0, along.y + 0.0, along.z + 0.0)
            };
            return Some(Self {
                normal_scale,
                point_scale,
                point,
                rise: placed_rise,
                across: Vector3::new(across_at.x + 0.0, across_at.y + 0.0, across_at.z + 0.0),
                turn: Vector3::new(turn.x + 0.0, turn.y + 0.0, turn.z + 0.0),
                along: placed_along,
                along_u: isoline.along_u,
            });
        } else {
            let normal_scale = 3.0 * placed.scale * placed.scale * l1(along) * derivative;
            let point = placed.point(point);
            let point_scale =
                point.x.abs() + point.y.abs() + point.z.abs() + 3.0 * placed.scale * local;
            let placed_rise = placed.vector(rise);
            let placed_along = if wide == 1.0 {
                placed_rise
            } else {
                placed.vector(along)
            };
            Self {
                normal_scale,
                point_scale,
                point,
                rise: placed_rise,
                across: placed.vector(across_at),
                turn: placed.vector(turn),
                along: placed_along,
                along_u: isoline.along_u,
            }
        };
        (span.normal_scale.is_normal()
            && span.point.is_finite()
            && span.rise.is_finite()
            && span.across.is_finite()
            && span.turn.is_finite()
            && span.along.is_finite())
        .then_some(span)
    }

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

    fn normal(&self) -> (Vector3, Vector3) {
        if self.along_u {
            (self.along.cross(self.across), self.along.cross(self.turn))
        } else {
            (self.across.cross(self.along), self.turn.cross(self.along))
        }
    }
}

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

#[inline]
fn span(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<usize> {
    let low = *knots.get(degree)?;
    let high = *knots.get(count)?;
    if !(low..=high).contains(&t) || count <= degree {
        return None;
    }
    if count == degree + 1 {
        return (low < high).then_some(degree);
    }
    if t >= high {
        return (degree..count).rev().find(|&i| knots[i] < knots[i + 1]);
    }
    let found = knots[degree..=count].partition_point(|knot| *knot <= t) + degree;
    found.checked_sub(1)
}

#[inline]
fn bspline_span_steps(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: f64,
    hint: Option<usize>,
) -> Option<(usize, usize)> {
    let required = count.checked_add(degree)?.checked_add(1)?;
    if count <= degree || knots.len() < required {
        return None;
    }
    if t >= knots[count] {
        let last = (degree..count)
            .rev()
            .find(|&s| knots[s] < knots[s + 1])
            .unwrap_or(count - 1);
        return Some((last, 0));
    }
    if t <= knots[degree] || count - degree == 1 {
        let first = (degree..count)
            .find(|&s| knots[s] < knots[s + 1])
            .unwrap_or(degree);
        return Some((first, 0));
    }
    if let Some(h) = hint {
        if degree <= h && h < count && knots[h] <= t && t < knots[h + 1] {
            return Some((h, 0));
        }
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
    nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
        eval,
        surface,
        wrapped_into_domain(surface, [u, v], domain),
        domain,
        &placement,
        span_hint,
    )
}

const LOCAL_PATCH_MAX_DEGREE: usize = 5;
const LOCAL_PATCH_SUPPORT: usize = LOCAL_PATCH_MAX_DEGREE + 1;
const LOCAL_CUBIC_SUPPORT: usize = 4;

#[derive(Clone, Copy)]
struct DyadicBezier {
    low: f64,
    high: f64,
    width: f64,
    inv: f64,
}

impl DyadicBezier {
    #[inline]
    fn detect(knots: &[f64], span: usize, degree: usize) -> Option<Self> {
        if !(2..=4).contains(&degree) {
            return None;
        }
        let k = knots.get(span + 1 - degree..=span + degree)?;
        if k.len() != 2 * degree {
            return None;
        }
        let (low, high) = if degree == 2 && k[0] == k[1] && k[2] == k[3] {
            (k[1], k[2])
        } else if degree == 3 && k[0] == k[1] && k[1] == k[2] && k[3] == k[4] && k[4] == k[5] {
            (k[2], k[3])
        } else if degree == 4
            && k[0] == k[1]
            && k[1] == k[2]
            && k[2] == k[3]
            && k[4] == k[5]
            && k[5] == k[6]
            && k[6] == k[7]
        {
            (k[3], k[4])
        } else {
            return None;
        };
        let width = high - low;
        // Restrict closed-form Bernstein to power-of-two widths so every basis
        // and derivative bit matches Cox-de Boor (`basis_order`).
        if low.is_finite()
            && high.is_finite()
            && width.is_normal()
            && width.to_bits().trailing_zeros() >= 52
        {
            let inv = 1.0 / width;
            if inv.is_normal() && (degree != 4 || (1.0e-60..=1.0e60).contains(&width)) {
                return Some(Self {
                    low,
                    high,
                    width,
                    inv,
                });
            }
        }
        None
    }
}

const LOCAL_INV_DENOM_LEN: usize = LOCAL_PATCH_MAX_DEGREE * (LOCAL_PATCH_MAX_DEGREE + 1) / 2;

#[inline]
const fn tri_offset(j: usize, r: usize) -> usize {
    j * (j - 1) / 2 + r
}

#[derive(Clone)]
enum LocalPatchPoles {
    PolyCubic([[[f64; 3]; LOCAL_CUBIC_SUPPORT]; LOCAL_CUBIC_SUPPORT]),
    RatCubic([[[f64; 4]; LOCAL_CUBIC_SUPPORT]; LOCAL_CUBIC_SUPPORT]),
    Rat5x4(Box<[[[f64; 4]; 4]; 5]>),
    Rat4x5(Box<[[[f64; 4]; 5]; 4]>),
    HighDeg(Box<[[[f64; 4]; LOCAL_PATCH_SUPPORT]; LOCAL_PATCH_SUPPORT]>),
}

/// Compact local control net for a single `(u_span, v_span)` of a degree
/// `<= 5` NURBS surface, pre-packing contiguous pole rows (and pre-multiplying
/// homogeneous `(p.x * w, p.y * w, p.z * w, w)` for rational spans) plus
/// precomputed dyadic Bézier metadata once per span across repeated Newton
/// iterates.
#[inline]
fn copy_local_knots(
    knots: &[f64],
    span: usize,
    degree: usize,
) -> Option<[f64; 2 * LOCAL_PATCH_MAX_DEGREE]> {
    if !(1..=LOCAL_PATCH_MAX_DEGREE).contains(&degree) {
        return None;
    }
    let start = (span + 1).checked_sub(degree)?;
    let src = knots.get(start..=span + degree)?;
    let mut out = [0.0; 2 * LOCAL_PATCH_MAX_DEGREE];
    out[..2 * degree].copy_from_slice(src);
    Some(out)
}

#[inline]
fn compute_inv_denom(
    k: &[f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    degree: usize,
) -> ([f64; LOCAL_INV_DENOM_LEN], bool) {
    let mut out = [0.0; LOCAL_INV_DENOM_LEN];
    let mut all_inv = true;
    if (2..=LOCAL_PATCH_MAX_DEGREE).contains(&degree) {
        for j in 1..=degree {
            let base = tri_offset(j, 0);
            for r in 0..j {
                let denom = k[degree + r] - k[degree - j + r];
                let inv = 1.0 / denom;
                if denom.is_normal() && inv.is_normal() {
                    out[base + r] = inv;
                } else {
                    all_inv = false;
                }
            }
        }
    }
    (out, all_inv)
}

#[derive(Clone)]
pub(crate) struct LocalSurfacePatch<'a> {
    surface: &'a NurbsSurface,
    u_span: usize,
    v_span: usize,
    u_degree: usize,
    v_degree: usize,
    rational: bool,
    valid: bool,
    all_inv: [bool; 2],
    hit_u: [f64; 2],
    hit_v: [f64; 2],
    u_bezier: Option<DyadicBezier>,
    v_bezier: Option<DyadicBezier>,
    u_local_knots: [f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    v_local_knots: [f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    u_inv_denom: [f64; LOCAL_INV_DENOM_LEN],
    v_inv_denom: [f64; LOCAL_INV_DENOM_LEN],
    poles: LocalPatchPoles,
}

impl<'a> LocalSurfacePatch<'a> {
    #[inline]
    fn matches(&self, surface: &'a NurbsSurface, u_span: usize, v_span: usize) -> bool {
        std::ptr::eq(self.surface, surface) && self.u_span == u_span && self.v_span == v_span
    }

    fn fill_header(
        &mut self,
        surface: &'a NurbsSurface,
        (u_span, v_span): (usize, usize),
        (u_degree, v_degree): (usize, usize),
        rational: bool,
        (u_knots, v_knots): (&[f64], &[f64]),
    ) -> Option<()> {
        let hit_u = [*u_knots.get(u_span)?, *u_knots.get(u_span + 1)?];
        let hit_v = [*v_knots.get(v_span)?, *v_knots.get(v_span + 1)?];
        let u_bezier = DyadicBezier::detect(u_knots, u_span, u_degree);
        let v_bezier = DyadicBezier::detect(v_knots, v_span, v_degree);
        let u_local_knots = copy_local_knots(u_knots, u_span, u_degree)?;
        let v_local_knots = copy_local_knots(v_knots, v_span, v_degree)?;
        let (u_inv_denom, u_all_inv) = if u_bezier.is_some() {
            ([0.0; LOCAL_INV_DENOM_LEN], false)
        } else {
            compute_inv_denom(&u_local_knots, u_degree)
        };
        let (v_inv_denom, v_all_inv) = if v_bezier.is_some() {
            ([0.0; LOCAL_INV_DENOM_LEN], false)
        } else {
            compute_inv_denom(&v_local_knots, v_degree)
        };
        self.surface = surface;
        self.u_span = u_span;
        self.v_span = v_span;
        self.u_degree = u_degree;
        self.v_degree = v_degree;
        self.rational = rational;
        self.all_inv = [u_all_inv, v_all_inv];
        self.hit_u = hit_u;
        self.hit_v = hit_v;
        self.u_bezier = u_bezier;
        self.v_bezier = v_bezier;
        self.u_local_knots = u_local_knots;
        self.v_local_knots = v_local_knots;
        self.u_inv_denom = u_inv_denom;
        self.v_inv_denom = v_inv_denom;
        Some(())
    }

    fn alloc_box(surface: &'a NurbsSurface, poles: LocalPatchPoles) -> Box<Self> {
        Box::new(Self {
            surface,
            u_span: 0,
            v_span: 0,
            u_degree: 0,
            v_degree: 0,
            rational: false,
            valid: false,
            all_inv: [false, false],
            hit_u: [0.0; 2],
            hit_v: [0.0; 2],
            u_bezier: None,
            v_bezier: None,
            u_local_knots: [0.0; 2 * LOCAL_PATCH_MAX_DEGREE],
            v_local_knots: [0.0; 2 * LOCAL_PATCH_MAX_DEGREE],
            u_inv_denom: [0.0; LOCAL_INV_DENOM_LEN],
            v_inv_denom: [0.0; LOCAL_INV_DENOM_LEN],
            poles,
        })
    }

    fn populate_poly_cubic_into<'s>(
        slot: &'s mut Option<Box<Self>>,
        surface: &'a NurbsSurface,
        u_span: usize,
        v_span: usize,
        u_degree: usize,
        v_degree: usize,
    ) -> Option<&'s Self> {
        let u_start = u_span.checked_sub(u_degree)?;
        let v_start = v_span.checked_sub(v_degree)?;
        let nu = u_degree + 1;
        let nv = v_degree + 1;
        if nu > LOCAL_CUBIC_SUPPORT || nv > LOCAL_CUBIC_SUPPORT {
            return None;
        }
        let NurbsPoleGrid::Polynomial { rows } = surface.pole_grid() else {
            return None;
        };
        let active_rows = rows.get(u_start..=u_span)?;
        for row in active_rows {
            if row.len() <= v_span {
                return None;
            }
        }
        let u_knots = surface.u_knots().as_slice();
        let v_knots = surface.v_knots().as_slice();
        if !matches!(
            slot.as_deref(),
            Some(existing) if matches!(existing.poles, LocalPatchPoles::PolyCubic(_))
        ) {
            *slot = Some(Self::alloc_box(
                surface,
                LocalPatchPoles::PolyCubic([[[0.0; 3]; LOCAL_CUBIC_SUPPORT]; LOCAL_CUBIC_SUPPORT]),
            ));
        }
        let patch = slot.as_deref_mut()?;
        patch.fill_header(
            surface,
            (u_span, v_span),
            (u_degree, v_degree),
            false,
            (u_knots, v_knots),
        )?;
        patch.valid = true;
        if let LocalPatchPoles::PolyCubic(dst_rows) = &mut patch.poles {
            for (a, row) in active_rows.iter().enumerate() {
                let cols = &row[v_start..=v_span];
                let dst_row = &mut dst_rows[a];
                for (b, pole) in cols.iter().enumerate() {
                    let p = pole.get();
                    dst_row[b] = [p.x, p.y, p.z];
                }
            }
        }
        Some(patch)
    }

    fn populate_rational_into<'s>(
        slot: &'s mut Option<Box<Self>>,
        surface: &'a NurbsSurface,
        u_span: usize,
        v_span: usize,
        u_degree: usize,
        v_degree: usize,
    ) -> Option<&'s Self> {
        let u_start = u_span.checked_sub(u_degree)?;
        let v_start = v_span.checked_sub(v_degree)?;
        let nu = u_degree + 1;
        let nv = v_degree + 1;
        if nu > LOCAL_PATCH_SUPPORT || nv > LOCAL_PATCH_SUPPORT {
            return None;
        }
        let NurbsPoleGrid::Rational { rows } = surface.pole_grid() else {
            return None;
        };
        let active_rows = rows.get(u_start..=u_span)?;
        for row in active_rows {
            if row.len() <= v_span {
                return None;
            }
        }
        let u_knots = surface.u_knots().as_slice();
        let v_knots = surface.v_knots().as_slice();
        match (nu, nv) {
            (1..=LOCAL_CUBIC_SUPPORT, 1..=LOCAL_CUBIC_SUPPORT) => {
                if !matches!(
                    slot.as_deref(),
                    Some(existing) if matches!(existing.poles, LocalPatchPoles::RatCubic(_))
                ) {
                    *slot = Some(Self::alloc_box(
                        surface,
                        LocalPatchPoles::RatCubic(
                            [[[0.0; 4]; LOCAL_CUBIC_SUPPORT]; LOCAL_CUBIC_SUPPORT],
                        ),
                    ));
                }
            }
            (5, 4) => {
                if !matches!(
                    slot.as_deref(),
                    Some(existing) if matches!(existing.poles, LocalPatchPoles::Rat5x4(_))
                ) {
                    *slot = Some(Self::alloc_box(
                        surface,
                        LocalPatchPoles::Rat5x4(Box::new([[[0.0; 4]; 4]; 5])),
                    ));
                }
            }
            (4, 5) => {
                if !matches!(
                    slot.as_deref(),
                    Some(existing) if matches!(existing.poles, LocalPatchPoles::Rat4x5(_))
                ) {
                    *slot = Some(Self::alloc_box(
                        surface,
                        LocalPatchPoles::Rat4x5(Box::new([[[0.0; 4]; 5]; 4])),
                    ));
                }
            }
            _ => {
                if !matches!(
                    slot.as_deref(),
                    Some(existing) if matches!(existing.poles, LocalPatchPoles::HighDeg(_))
                ) {
                    *slot = Some(Self::alloc_box(
                        surface,
                        LocalPatchPoles::HighDeg(Box::new(
                            [[[0.0; 4]; LOCAL_PATCH_SUPPORT]; LOCAL_PATCH_SUPPORT],
                        )),
                    ));
                }
            }
        }
        let patch = slot.as_deref_mut()?;
        patch.fill_header(
            surface,
            (u_span, v_span),
            (u_degree, v_degree),
            true,
            (u_knots, v_knots),
        )?;
        let mut valid = true;
        macro_rules! fill_rat_rows {
            ($dst_rows:expr, $lbl:tt) => {
                $lbl: for (a, row) in active_rows.iter().enumerate() {
                    let cols = &row[v_start..=v_span];
                    let dst_row = &mut $dst_rows[a];
                    for (b, pole) in cols.iter().enumerate() {
                        let p = pole.point.get();
                        let w = pole.weight.get();
                        if !w.is_normal() {
                            valid = false;
                            break $lbl;
                        }
                        dst_row[b] = [p.x * w, p.y * w, p.z * w, w];
                    }
                }
            };
        }
        match &mut patch.poles {
            LocalPatchPoles::RatCubic(dst_rows) => fill_rat_rows!(dst_rows, 'rows_cubic),
            LocalPatchPoles::Rat5x4(dst_rows) => fill_rat_rows!(dst_rows, 'rows_5x4),
            LocalPatchPoles::Rat4x5(dst_rows) => fill_rat_rows!(dst_rows, 'rows_4x5),
            LocalPatchPoles::HighDeg(dst_rows) => fill_rat_rows!(dst_rows, 'rows_high),
            LocalPatchPoles::PolyCubic(_) => return None,
        }
        patch.valid = valid;
        Some(patch)
    }
}

#[inline]
fn eval_basis_all_inv_p3(
    k: &[f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    inv_d: &[f64; LOCAL_INV_DENOM_LEN],
    t: f64,
    vals: &mut [f64; 4],
    slopes: &mut [f64; 4],
) -> bool {
    // j = 1 (base = 0)
    let l1 = t - k[2];
    let rt1 = k[3] - t;
    let q0 = inv_d[0];
    let mut n0 = rt1 * q0;
    let mut n1 = l1 * q0;
    // j = 2 (base = 1)
    let l2 = t - k[1];
    let rt2 = k[4] - t;
    let q0 = n0 * inv_d[1];
    let q1 = n1 * inv_d[2];
    n0 = rt1 * q0;
    let mut saved = l2 * q0;
    n1 = saved + rt2 * q1;
    let n2 = l1 * q1;
    // j = 3 (base = 3)
    let l3 = t - k[0];
    let rt3 = k[5] - t;
    let r0 = n0 * inv_d[3];
    let r1 = n1 * inv_d[4];
    let r2 = n2 * inv_d[5];
    vals[0] = rt1 * r0;
    saved = l3 * r0;
    vals[1] = saved + rt2 * r1;
    saved = l2 * r1;
    vals[2] = saved + rt3 * r2;
    vals[3] = l1 * r2;
    slopes[0] = 3.0 * (0.0 - r0);
    slopes[1] = 3.0 * (r0 - r1);
    slopes[2] = 3.0 * (r1 - r2);
    slopes[3] = 3.0 * r2;
    all_finite_pair::<4>(vals, slopes)
}

#[inline]
fn eval_basis_all_inv_p4(
    k: &[f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    inv_d: &[f64; LOCAL_INV_DENOM_LEN],
    t: f64,
    vals: &mut [f64; 5],
    slopes: &mut [f64; 5],
) -> bool {
    // j = 1 (base = 0)
    let l1 = t - k[3];
    let rt1 = k[4] - t;
    let q0 = inv_d[0];
    let n0 = rt1 * q0;
    let n1 = l1 * q0;
    // j = 2 (base = 1)
    let l2 = t - k[2];
    let rt2 = k[5] - t;
    let q0 = n0 * inv_d[1];
    let q1 = n1 * inv_d[2];
    let n0 = rt1 * q0;
    let n1 = l2 * q0 + rt2 * q1;
    let n2 = l1 * q1;
    // j = 3 (base = 3)
    let l3 = t - k[1];
    let rt3 = k[6] - t;
    let q0 = n0 * inv_d[3];
    let q1 = n1 * inv_d[4];
    let q2 = n2 * inv_d[5];
    let n0 = rt1 * q0;
    let n1 = l3 * q0 + rt2 * q1;
    let n2 = l2 * q1 + rt3 * q2;
    let n3 = l1 * q2;
    // j = 4 (base = 6)
    let l4 = t - k[0];
    let rt4 = k[7] - t;
    let r0 = n0 * inv_d[6];
    let r1 = n1 * inv_d[7];
    let r2 = n2 * inv_d[8];
    let r3 = n3 * inv_d[9];
    vals[0] = rt1 * r0;
    vals[1] = l4 * r0 + rt2 * r1;
    vals[2] = l3 * r1 + rt3 * r2;
    vals[3] = l2 * r2 + rt4 * r3;
    vals[4] = l1 * r3;
    slopes[0] = 4.0 * (0.0 - r0);
    slopes[1] = 4.0 * (r0 - r1);
    slopes[2] = 4.0 * (r1 - r2);
    slopes[3] = 4.0 * (r2 - r3);
    slopes[4] = 4.0 * r3;
    all_finite_pair::<5>(vals, slopes)
}

#[inline]
fn contract_rat_5x4(
    poles: &[[[f64; 4]; 4]; 5],
    u_vals: &[f64; 5],
    u_slopes: &[f64; 5],
    v_vals: &[f64; 4],
    v_slopes: &[f64; 4],
) -> ([f64; 4], [f64; 4], [f64; 4]) {
    let mut p_xy = [0.0; 2];
    let mut p_zw = [0.0; 2];
    let mut u_xy = [0.0; 2];
    let mut u_zw = [0.0; 2];
    let mut v_xy = [0.0; 2];
    let mut v_zw = [0.0; 2];
    let (vb0, vb1, vb2, vb3) = (v_vals[0], v_vals[1], v_vals[2], v_vals[3]);
    let (sb0, sb1, sb2, sb3) = (v_slopes[0], v_slopes[1], v_slopes[2], v_slopes[3]);
    for a in 0..5 {
        let row = &poles[a];
        let h0 = row[0];
        let mut r_xy = [vb0 * h0[0], vb0 * h0[1]];
        let mut r_zw = [vb0 * h0[2], vb0 * h0[3]];
        let mut d_xy = [sb0 * h0[0], sb0 * h0[1]];
        let mut d_zw = [sb0 * h0[2], sb0 * h0[3]];
        for (h, (vb, sb)) in [
            (row[1], (vb1, sb1)),
            (row[2], (vb2, sb2)),
            (row[3], (vb3, sb3)),
        ] {
            r_xy = [r_xy[0] + vb * h[0], r_xy[1] + vb * h[1]];
            r_zw = [r_zw[0] + vb * h[2], r_zw[1] + vb * h[3]];
            d_xy = [d_xy[0] + sb * h[0], d_xy[1] + sb * h[1]];
            d_zw = [d_zw[0] + sb * h[2], d_zw[1] + sb * h[3]];
        }
        let ua = u_vals[a];
        let sa = u_slopes[a];
        p_xy = [p_xy[0] + ua * r_xy[0], p_xy[1] + ua * r_xy[1]];
        p_zw = [p_zw[0] + ua * r_zw[0], p_zw[1] + ua * r_zw[1]];
        u_xy = [u_xy[0] + sa * r_xy[0], u_xy[1] + sa * r_xy[1]];
        u_zw = [u_zw[0] + sa * r_zw[0], u_zw[1] + sa * r_zw[1]];
        v_xy = [v_xy[0] + ua * d_xy[0], v_xy[1] + ua * d_xy[1]];
        v_zw = [v_zw[0] + ua * d_zw[0], v_zw[1] + ua * d_zw[1]];
    }
    (
        [p_xy[0], p_xy[1], p_zw[0], p_zw[1]],
        [u_xy[0], u_xy[1], u_zw[0], u_zw[1]],
        [v_xy[0], v_xy[1], v_zw[0], v_zw[1]],
    )
}

#[inline]
fn contract_rat_4x5(
    poles: &[[[f64; 4]; 5]; 4],
    u_vals: &[f64; 4],
    u_slopes: &[f64; 4],
    v_vals: &[f64; 5],
    v_slopes: &[f64; 5],
) -> ([f64; 4], [f64; 4], [f64; 4]) {
    let mut p_xy = [0.0; 2];
    let mut p_zw = [0.0; 2];
    let mut u_xy = [0.0; 2];
    let mut u_zw = [0.0; 2];
    let mut v_xy = [0.0; 2];
    let mut v_zw = [0.0; 2];
    for a in 0..4 {
        let row = &poles[a];
        let h0 = row[0];
        let vb0 = v_vals[0];
        let sb0 = v_slopes[0];
        let mut r_xy = [vb0 * h0[0], vb0 * h0[1]];
        let mut r_zw = [vb0 * h0[2], vb0 * h0[3]];
        let mut d_xy = [sb0 * h0[0], sb0 * h0[1]];
        let mut d_zw = [sb0 * h0[2], sb0 * h0[3]];
        for b in 1..5 {
            let h = row[b];
            let vb = v_vals[b];
            let sb = v_slopes[b];
            r_xy = [r_xy[0] + vb * h[0], r_xy[1] + vb * h[1]];
            r_zw = [r_zw[0] + vb * h[2], r_zw[1] + vb * h[3]];
            d_xy = [d_xy[0] + sb * h[0], d_xy[1] + sb * h[1]];
            d_zw = [d_zw[0] + sb * h[2], d_zw[1] + sb * h[3]];
        }
        let ua = u_vals[a];
        let sa = u_slopes[a];
        p_xy = [p_xy[0] + ua * r_xy[0], p_xy[1] + ua * r_xy[1]];
        p_zw = [p_zw[0] + ua * r_zw[0], p_zw[1] + ua * r_zw[1]];
        u_xy = [u_xy[0] + sa * r_xy[0], u_xy[1] + sa * r_xy[1]];
        u_zw = [u_zw[0] + sa * r_zw[0], u_zw[1] + sa * r_zw[1]];
        v_xy = [v_xy[0] + ua * d_xy[0], v_xy[1] + ua * d_xy[1]];
        v_zw = [v_zw[0] + ua * d_zw[0], v_zw[1] + ua * d_zw[1]];
    }
    (
        [p_xy[0], p_xy[1], p_zw[0], p_zw[1]],
        [u_xy[0], u_xy[1], u_zw[0], u_zw[1]],
        [v_xy[0], v_xy[1], v_zw[0], v_zw[1]],
    )
}

#[inline]
fn contract_raw_partials_rows<
    const NU: usize,
    const NV: usize,
    const ROWS: usize,
    const COLS: usize,
    const RATIONAL: bool,
>(
    poles: &[[[f64; 4]; COLS]; ROWS],
    u_vals: &[f64; NU],
    u_slopes: &[f64; NU],
    v_vals: &[f64; NV],
    v_slopes: &[f64; NV],
) -> ([f64; 4], [f64; 4], [f64; 4]) {
    let mut p_lo = [0.0; 2];
    let mut p_hi = [0.0; 2];
    let mut u_lo = [0.0; 2];
    let mut u_hi = [0.0; 2];
    let mut v_lo = [0.0; 2];
    let mut v_hi = [0.0; 2];
    for a in 0..NU {
        let row = &poles[a];
        let mut r_lo = [0.0; 2];
        let mut r_hi = [0.0; 2];
        let mut d_lo = [0.0; 2];
        let mut d_hi = [0.0; 2];
        for b in 0..NV {
            let h = row[b];
            let vb = v_vals[b];
            let sb = v_slopes[b];
            r_lo = [r_lo[0] + vb * h[0], r_lo[1] + vb * h[1]];
            r_hi[0] += vb * h[2];
            d_lo = [d_lo[0] + sb * h[0], d_lo[1] + sb * h[1]];
            d_hi[0] += sb * h[2];
            if RATIONAL {
                r_hi[1] += vb * h[3];
                d_hi[1] += sb * h[3];
            }
        }
        let ua = u_vals[a];
        let sa = u_slopes[a];
        p_lo = [p_lo[0] + ua * r_lo[0], p_lo[1] + ua * r_lo[1]];
        p_hi[0] += ua * r_hi[0];
        u_lo = [u_lo[0] + sa * r_lo[0], u_lo[1] + sa * r_lo[1]];
        u_hi[0] += sa * r_hi[0];
        v_lo = [v_lo[0] + ua * d_lo[0], v_lo[1] + ua * d_lo[1]];
        v_hi[0] += ua * d_hi[0];
        if RATIONAL {
            p_hi[1] += ua * r_hi[1];
            u_hi[1] += sa * r_hi[1];
            v_hi[1] += ua * d_hi[1];
        }
    }
    (
        [p_lo[0], p_lo[1], p_hi[0], p_hi[1]],
        [u_lo[0], u_lo[1], u_hi[0], u_hi[1]],
        [v_lo[0], v_lo[1], v_hi[0], v_hi[1]],
    )
}

#[inline]
fn accumulate_poly_partials_row(
    cols: &[FinitePoint3],
    v_vals: &[f64],
    v_slopes: &[f64],
    (ua, sa): (f64, f64),
    (point, du_lanes, dv_lanes): (&mut [f64; 4], &mut [f64; 4], &mut [f64; 4]),
) {
    let mut row_val = [0.0; 3];
    let mut row_dv = [0.0; 3];
    for (b, pole) in cols.iter().enumerate() {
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

#[inline]
fn accumulate_rational_partials_row(
    cols: &[cadmpeg_ir::geometry::nurbs::WeightedPole3<FinitePoint3>],
    v_vals: &[f64],
    v_slopes: &[f64],
    (ua, sa): (f64, f64),
    (point, du_lanes, dv_lanes): (&mut [f64; 4], &mut [f64; 4], &mut [f64; 4]),
) -> bool {
    let mut row_val = [0.0; 4];
    let mut row_dv = [0.0; 4];
    for (b, pole) in cols.iter().enumerate() {
        let p = pole.point.get();
        let w = pole.weight.get();
        if !w.is_normal() {
            return false;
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
    for lane in 0..4 {
        point[lane] += ua * row_val[lane];
        du_lanes[lane] += sa * row_val[lane];
        dv_lanes[lane] += ua * row_dv[lane];
    }
    true
}

#[inline]
fn accumulate_poly_point_row(cols: &[FinitePoint3], v_vals: &[f64], ua: f64, point: &mut [f64; 3]) {
    let mut row_val = [0.0; 3];
    for (b, pole) in cols.iter().enumerate() {
        let p = pole.get();
        let vb = v_vals[b];
        row_val[0] += vb * p.x;
        row_val[1] += vb * p.y;
        row_val[2] += vb * p.z;
    }
    point[0] += ua * row_val[0];
    point[1] += ua * row_val[1];
    point[2] += ua * row_val[2];
}

#[inline]
fn accumulate_rational_point_row(
    cols: &[cadmpeg_ir::geometry::nurbs::WeightedPole3<FinitePoint3>],
    v_vals: &[f64],
    ua: f64,
    point: &mut [f64; 4],
) -> bool {
    let mut row_val = [0.0; 4];
    for (b, pole) in cols.iter().enumerate() {
        let p = pole.point.get();
        let w = pole.weight.get();
        if !w.is_normal() {
            return false;
        }
        let vb = v_vals[b];
        row_val[0] += vb * (p.x * w);
        row_val[1] += vb * (p.y * w);
        row_val[2] += vb * (p.z * w);
        row_val[3] += vb * w;
    }
    for lane in 0..4 {
        point[lane] += ua * row_val[lane];
    }
    true
}

#[inline]
fn project_rational_point(point: [f64; 4]) -> Option<Point3> {
    let weight = point[3];
    if !weight.is_normal() {
        return None;
    }
    let inv_w = 1.0 / weight;
    if !inv_w.is_normal() {
        return None;
    }
    Some(Point3::new(
        point[0] * inv_w,
        point[1] * inv_w,
        point[2] * inv_w,
    ))
}

#[inline]
fn for_each_fixed_row<P, const NU: usize, const NV: usize>(
    rows: &[Vec<P>],
    u_start: usize,
    v_start: usize,
    mut visit: impl FnMut(usize, &[P; NV]) -> bool,
) -> bool {
    let Some(active_rows): Option<&[_; NU]> = rows
        .get(u_start..u_start + NU)
        .and_then(|s| s.try_into().ok())
    else {
        return false;
    };
    for (a, active_row) in active_rows.iter().enumerate() {
        let Some(active_cols): Option<&[_; NV]> = active_row
            .get(v_start..v_start + NV)
            .and_then(|s| s.try_into().ok())
        else {
            return false;
        };
        if !visit(a, active_cols) {
            return false;
        }
    }
    true
}

#[inline]
fn eval_surface_basis_fixed<const PU: usize, const PV: usize, const NU: usize, const NV: usize>(
    eval: &Eval<'_, '_>,
    (u_knots, v_knots): (&[f64], &[f64]),
    (u_span, v_span): (usize, usize),
    (u, v): (f64, f64),
    (u_vals, u_slopes): (&mut [f64; NU], &mut [f64; NU]),
    (v_vals, v_slopes): (&mut [f64; NV], &mut [f64; NV]),
) -> Measure<bool> {
    if !eval_basis_fixed::<NU, PU>(u_knots, u_span, u, u_vals, u_slopes)
        || !eval_basis_fixed::<NV, PV>(v_knots, v_span, v, v_vals, v_slopes)
    {
        return Ok(false);
    }
    eval.charge(NU * NV + NU * (NU + 1) + NV * (NV + 1))?;
    Ok(true)
}

fn contract_surface_partials_from_patch_fixed<
    const PU: usize,
    const PV: usize,
    const NU: usize,
    const NV: usize,
    const RATIONAL: bool,
>(
    eval: &Eval<'_, '_>,
    patch: &LocalSurfacePatch<'_>,
    u: f64,
    v: f64,
    placement: &Placement,
) -> Measure<Option<Partials>> {
    const {
        assert!(NU == PU + 1);
        assert!(NV == PV + 1);
        assert!(NU <= LOCAL_PATCH_SUPPORT);
        assert!(NV <= LOCAL_PATCH_SUPPORT);
    }
    macro_rules! eval_patch_axis {
        ($n:expr, $p:expr, $bezier:expr, $k:expr, $inv_d:expr, $all_inv:expr, $t:expr, $vals:expr, $slopes:expr) => {{
            const {
                assert!($p >= 1 && $p <= 5);
                assert!($n == $p + 1);
            }
            let ok_axis = if $p == 1 {
                let left1 = $t - $k[0];
                let right1 = $k[1] - $t;
                let denom = right1 + left1;
                let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
                $vals[0] = right1 * ratio;
                $vals[1] = left1 * ratio;
                $slopes[0] = -ratio;
                $slopes[1] = ratio;
                $vals[0].is_finite() && $vals[1].is_finite() && ratio.is_finite()
            } else if let Some(bez) = $bezier {
                match eval_dyadic_bezier_fixed::<$n, $p>(bez, $t, $vals, $slopes) {
                    Some(ok) => ok,
                    None => eval_bezier_basis_from_patch_fixed::<$n, $p>(
                        None, $k, $inv_d, $all_inv, $t, $vals, $slopes,
                    ),
                }
            } else if $all_inv && $p == 3 {
                let Some(v4) = (&mut $vals[..]).try_into().ok() else {
                    return Ok(None);
                };
                let Some(s4) = (&mut $slopes[..]).try_into().ok() else {
                    return Ok(None);
                };
                eval_basis_all_inv_p3($k, $inv_d, $t, v4, s4)
            } else if $all_inv && $p == 4 {
                let Some(v5) = (&mut $vals[..]).try_into().ok() else {
                    return Ok(None);
                };
                let Some(s5) = (&mut $slopes[..]).try_into().ok() else {
                    return Ok(None);
                };
                eval_basis_all_inv_p4($k, $inv_d, $t, v5, s5)
            } else if $all_inv {
                let p_f64 = const { [0.0, 1.0, 2.0, 3.0, 4.0, 5.0][$p] };
                let mut left = [0.0; $n];
                let mut right = [0.0; $n];
                let mut ratios = [0.0; $n];
                let mut row = [0.0; $n];
                row[0] = 1.0;
                for j in 1..$p {
                    left[j] = $t - $k[$p - j];
                    right[j] = $k[$p - 1 + j] - $t;
                    let base = tri_offset(j, 0);
                    for r in 0..j {
                        ratios[r] = row[r] * $inv_d[base + r];
                    }
                    let mut saved = 0.0;
                    for r in 0..j {
                        let ratio = ratios[r];
                        row[r] = saved + right[r + 1] * ratio;
                        saved = left[j - r] * ratio;
                    }
                    row[j] = saved;
                }
                left[$p] = $t - $k[0];
                right[$p] = $k[2 * $p - 1] - $t;
                let base_p = tri_offset($p, 0);
                for r in 0..$p {
                    ratios[r] = row[r] * $inv_d[base_p + r];
                }
                let mut saved = 0.0;
                for r in 0..$p {
                    let ratio = ratios[r];
                    row[r] = saved + right[r + 1] * ratio;
                    saved = left[$p - r] * ratio;
                }
                row[$p] = saved;
                let mut ok = true;
                for r in 0..=$p {
                    $vals[r] = row[r];
                    let rising = if r >= 1 { ratios[r - 1] } else { 0.0 };
                    let falling = if r < $p { ratios[r] } else { 0.0 };
                    $slopes[r] = p_f64 * (rising - falling);
                    ok &= $vals[r].is_finite() && $slopes[r].is_finite();
                }
                ok
            } else {
                eval_bezier_basis_from_patch_fixed::<$n, $p>(
                    None, $k, $inv_d, false, $t, $vals, $slopes,
                )
            };
            ok_axis
        }};
    }
    let mut u_vals = [0.0; NU];
    let mut u_slopes = [0.0; NU];
    let mut v_vals = [0.0; NV];
    let mut v_slopes = [0.0; NV];
    if !eval_patch_axis!(
        NU,
        PU,
        patch.u_bezier,
        &patch.u_local_knots,
        &patch.u_inv_denom,
        patch.all_inv[0],
        u,
        &mut u_vals,
        &mut u_slopes
    ) || !eval_patch_axis!(
        NV,
        PV,
        patch.v_bezier,
        &patch.v_local_knots,
        &patch.v_inv_denom,
        patch.all_inv[1],
        v,
        &mut v_vals,
        &mut v_slopes
    ) {
        return Ok(None);
    }
    eval.charge(NU * NV + NU * (NU + 1) + NV * (NV + 1))?;
    if !patch.valid {
        return Ok(None);
    }
    let (point, du_lanes, dv_lanes) = if RATIONAL {
        match &patch.poles {
            LocalPatchPoles::RatCubic(poles)
                if NU <= LOCAL_CUBIC_SUPPORT && NV <= LOCAL_CUBIC_SUPPORT =>
            {
                contract_raw_partials_rows::<NU, NV, LOCAL_CUBIC_SUPPORT, LOCAL_CUBIC_SUPPORT, true>(
                    poles, &u_vals, &u_slopes, &v_vals, &v_slopes,
                )
            }
            LocalPatchPoles::Rat5x4(poles) if NU == 5 && NV == 4 => {
                let (Some(uv), Some(us), Some(vv), Some(vs)) = (
                    u_vals.as_slice().try_into().ok(),
                    u_slopes.as_slice().try_into().ok(),
                    v_vals.as_slice().try_into().ok(),
                    v_slopes.as_slice().try_into().ok(),
                ) else {
                    return Ok(None);
                };
                contract_rat_5x4(poles, uv, us, vv, vs)
            }
            LocalPatchPoles::Rat4x5(poles) if NU == 4 && NV == 5 => {
                let (Some(uv), Some(us), Some(vv), Some(vs)) = (
                    u_vals.as_slice().try_into().ok(),
                    u_slopes.as_slice().try_into().ok(),
                    v_vals.as_slice().try_into().ok(),
                    v_slopes.as_slice().try_into().ok(),
                ) else {
                    return Ok(None);
                };
                contract_rat_4x5(poles, uv, us, vv, vs)
            }
            LocalPatchPoles::HighDeg(poles) => {
                contract_raw_partials_rows::<NU, NV, LOCAL_PATCH_SUPPORT, LOCAL_PATCH_SUPPORT, true>(
                    poles, &u_vals, &u_slopes, &v_vals, &v_slopes,
                )
            }
            _ => return Ok(None),
        }
    } else {
        let LocalPatchPoles::PolyCubic(poles) = &patch.poles else {
            return Ok(None);
        };
        let mut point = [0.0; 4];
        let mut du_lanes = [0.0; 4];
        let mut dv_lanes = [0.0; 4];
        for a in 0..NU {
            let row = &poles[a];
            let mut row_val = [0.0; 3];
            let mut row_dv = [0.0; 3];
            for b in 0..NV {
                let p = row[b];
                let vb = v_vals[b];
                let sb = v_slopes[b];
                row_val[0] += vb * p[0];
                row_val[1] += vb * p[1];
                row_val[2] += vb * p[2];
                row_dv[0] += sb * p[0];
                row_dv[1] += sb * p[1];
                row_dv[2] += sb * p[2];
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
        (point, du_lanes, dv_lanes)
    };
    let (at, du, dv) = if RATIONAL {
        let weight = point[3];
        if !weight.is_normal() {
            return Ok(None);
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return Ok(None);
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
        return Ok(None);
    }
    if placement.class == PlacementClass::Identity {
        return Ok(Some(Partials {
            point: Point3::new(at.x + 0.0, at.y + 0.0, at.z + 0.0),
            du: Vector3::new(du.x + 0.0, du.y + 0.0, du.z + 0.0),
            dv: Vector3::new(dv.x + 0.0, dv.y + 0.0, dv.z + 0.0),
        }));
    }
    let rows = placement.transform.affine_rows();
    let map_pt = |p: Point3| {
        Point3::new(
            rows[0][0] * p.x + rows[0][1] * p.y + rows[0][2] * p.z + rows[0][3],
            rows[1][0] * p.x + rows[1][1] * p.y + rows[1][2] * p.z + rows[1][3],
            rows[2][0] * p.x + rows[2][1] * p.y + rows[2][2] * p.z + rows[2][3],
        )
    };
    let map_vec = |v: Vector3| {
        Vector3::new(
            rows[0][0] * v.x + rows[0][1] * v.y + rows[0][2] * v.z,
            rows[1][0] * v.x + rows[1][1] * v.y + rows[1][2] * v.z,
            rows[2][0] * v.x + rows[2][1] * v.y + rows[2][2] * v.z,
        )
    };
    Ok(Some(Partials {
        point: map_pt(at),
        du: map_vec(du),
        dv: map_vec(dv),
    }))
}

#[inline]
fn dispatch_patched_partials(
    eval: &Eval<'_, '_>,
    patch: &LocalSurfacePatch<'_>,
    u: f64,
    v: f64,
    placement: &Placement,
) -> Measure<Option<Partials>> {
    if !patch.rational {
        return match (patch.u_degree, patch.v_degree) {
            (3, 3) => contract_surface_partials_from_patch_fixed::<3, 3, 4, 4, false>(
                eval, patch, u, v, placement,
            ),
            (3, 2) => contract_surface_partials_from_patch_fixed::<3, 2, 4, 3, false>(
                eval, patch, u, v, placement,
            ),
            (2, 3) => contract_surface_partials_from_patch_fixed::<2, 3, 3, 4, false>(
                eval, patch, u, v, placement,
            ),
            (2, 2) => contract_surface_partials_from_patch_fixed::<2, 2, 3, 3, false>(
                eval, patch, u, v, placement,
            ),
            (1, 3) => contract_surface_partials_from_patch_fixed::<1, 3, 2, 4, false>(
                eval, patch, u, v, placement,
            ),
            (3, 1) => contract_surface_partials_from_patch_fixed::<3, 1, 4, 2, false>(
                eval, patch, u, v, placement,
            ),
            (1, 2) => contract_surface_partials_from_patch_fixed::<1, 2, 2, 3, false>(
                eval, patch, u, v, placement,
            ),
            (2, 1) => contract_surface_partials_from_patch_fixed::<2, 1, 3, 2, false>(
                eval, patch, u, v, placement,
            ),
            _ => Ok(None),
        };
    }
    match (patch.u_degree, patch.v_degree) {
        (4, 3) => contract_surface_partials_from_patch_fixed::<4, 3, 5, 4, true>(
            eval, patch, u, v, placement,
        ),
        (3, 4) => contract_surface_partials_from_patch_fixed::<3, 4, 4, 5, true>(
            eval, patch, u, v, placement,
        ),
        (4, 4) => contract_surface_partials_from_patch_fixed::<4, 4, 5, 5, true>(
            eval, patch, u, v, placement,
        ),
        (3, 3) => contract_surface_partials_from_patch_fixed::<3, 3, 4, 4, true>(
            eval, patch, u, v, placement,
        ),
        (3, 2) => contract_surface_partials_from_patch_fixed::<3, 2, 4, 3, true>(
            eval, patch, u, v, placement,
        ),
        (2, 3) => contract_surface_partials_from_patch_fixed::<2, 3, 3, 4, true>(
            eval, patch, u, v, placement,
        ),
        (2, 2) => contract_surface_partials_from_patch_fixed::<2, 2, 3, 3, true>(
            eval, patch, u, v, placement,
        ),
        (1, 3) => contract_surface_partials_from_patch_fixed::<1, 3, 2, 4, true>(
            eval, patch, u, v, placement,
        ),
        (3, 1) => contract_surface_partials_from_patch_fixed::<3, 1, 4, 2, true>(
            eval, patch, u, v, placement,
        ),
        (1, 2) => contract_surface_partials_from_patch_fixed::<1, 2, 2, 3, true>(
            eval, patch, u, v, placement,
        ),
        (2, 1) => contract_surface_partials_from_patch_fixed::<2, 1, 3, 2, true>(
            eval, patch, u, v, placement,
        ),
        (1, 1) => contract_surface_partials_from_patch_fixed::<1, 1, 2, 2, true>(
            eval, patch, u, v, placement,
        ),
        (4, 2) => contract_surface_partials_from_patch_fixed::<4, 2, 5, 3, true>(
            eval, patch, u, v, placement,
        ),
        (2, 4) => contract_surface_partials_from_patch_fixed::<2, 4, 3, 5, true>(
            eval, patch, u, v, placement,
        ),
        (4, 1) => contract_surface_partials_from_patch_fixed::<4, 1, 5, 2, true>(
            eval, patch, u, v, placement,
        ),
        (1, 4) => contract_surface_partials_from_patch_fixed::<1, 4, 2, 5, true>(
            eval, patch, u, v, placement,
        ),
        (5, 5) => contract_surface_partials_from_patch_fixed::<5, 5, 6, 6, true>(
            eval, patch, u, v, placement,
        ),
        (5, 4) => contract_surface_partials_from_patch_fixed::<5, 4, 6, 5, true>(
            eval, patch, u, v, placement,
        ),
        (4, 5) => contract_surface_partials_from_patch_fixed::<4, 5, 5, 6, true>(
            eval, patch, u, v, placement,
        ),
        (5, 3) => contract_surface_partials_from_patch_fixed::<5, 3, 6, 4, true>(
            eval, patch, u, v, placement,
        ),
        (3, 5) => contract_surface_partials_from_patch_fixed::<3, 5, 4, 6, true>(
            eval, patch, u, v, placement,
        ),
        (5, 2) => contract_surface_partials_from_patch_fixed::<5, 2, 6, 3, true>(
            eval, patch, u, v, placement,
        ),
        (2, 5) => contract_surface_partials_from_patch_fixed::<2, 5, 3, 6, true>(
            eval, patch, u, v, placement,
        ),
        (5, 1) => contract_surface_partials_from_patch_fixed::<5, 1, 6, 2, true>(
            eval, patch, u, v, placement,
        ),
        (1, 5) => contract_surface_partials_from_patch_fixed::<1, 5, 2, 6, true>(
            eval, patch, u, v, placement,
        ),
        _ => Ok(None),
    }
}

/// Fast binary64 partials evaluation reusing a cached `(u_span, v_span)` local
/// patch across Newton iterations (bit-identical to
/// [`nurbs_surface_fast_in_domain_with_hint`] on dyadic Bézier spans, within
/// `1e-12` relative rounding on non-dyadic knot spans via precomputed knot
/// reciprocals, with exact `WorkBudget` parity).
pub(crate) fn nurbs_surface_partials_fast_in_domain_patched<'a>(
    eval: &Eval<'_, '_>,
    surface: &'a NurbsSurface,
    [u, v]: [f64; 2],
    [[u0, u1], [v0, v1]]: [[f64; 2]; 2],
    placement: &Placement,
    span_hint: &mut Option<(usize, usize)>,
    patch_slot: &mut Option<Box<LocalSurfacePatch<'a>>>,
) -> Measure<Option<Partials>> {
    if let Some(patch) = patch_slot.as_deref() {
        if std::ptr::eq(patch.surface, surface)
            && u0 <= u
            && u <= u1
            && v0 <= v
            && v <= v1
            && patch.hit_u[0] <= u
            && u < patch.hit_u[1]
            && patch.hit_v[0] <= v
            && v < patch.hit_v[1]
        {
            *span_hint = Some((patch.u_span, patch.v_span));
            return dispatch_patched_partials(eval, patch, u, v, placement);
        }
    }
    let Some((at, rational)) =
        SurfaceEvalPoint::prepare(surface, [u, v], [[u0, u1], [v0, v1]], placement, span_hint)
    else {
        return Ok(None);
    };
    let SurfaceEvalPoint {
        u_degree,
        v_degree,
        u_span,
        v_span,
        u,
        v,
        ..
    } = at;
    if !rational
        && (1..=3).contains(&u_degree)
        && (1..=3).contains(&v_degree)
        && !(u_degree == 1 && v_degree == 1)
    {
        let patch = if patch_slot
            .as_deref()
            .is_some_and(|p| p.matches(surface, u_span, v_span))
        {
            patch_slot.as_deref()
        } else {
            LocalSurfacePatch::populate_poly_cubic_into(
                patch_slot, surface, u_span, v_span, u_degree, v_degree,
            )
        };
        if let Some(patch) = patch {
            return dispatch_patched_partials(eval, patch, u, v, placement);
        }
    }
    if rational
        && (1..=LOCAL_PATCH_MAX_DEGREE).contains(&u_degree)
        && (1..=LOCAL_PATCH_MAX_DEGREE).contains(&v_degree)
    {
        let patch = if patch_slot
            .as_deref()
            .is_some_and(|p| p.matches(surface, u_span, v_span))
        {
            patch_slot.as_deref()
        } else {
            LocalSurfacePatch::populate_rational_into(
                patch_slot, surface, u_span, v_span, u_degree, v_degree,
            )
        };
        if let Some(patch) = patch {
            return dispatch_patched_partials(eval, patch, u, v, placement);
        }
    }
    dispatch_contraction::<PartialsContraction>(eval, surface, &at, rational)
}

/// The value a control-grid contraction yields at one surface parameter.
pub(crate) trait Contraction {
    type Value;

    fn fixed<
        const PU: usize,
        const PV: usize,
        const NU: usize,
        const NV: usize,
        const RATIONAL: bool,
    >(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Self::Value>>;

    fn any_degree<const N: usize>(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Self::Value>>;
}

pub(crate) struct PartialsContraction;

impl Contraction for PartialsContraction {
    type Value = Partials;

    fn fixed<
        const PU: usize,
        const PV: usize,
        const NU: usize,
        const NV: usize,
        const RATIONAL: bool,
    >(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Partials>> {
        contract_surface_partials_fixed::<PU, PV, NU, NV, RATIONAL>(eval, surface, at_point)
    }

    fn any_degree<const N: usize>(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Partials>> {
        contract_surface_partials::<N>(eval, surface, at_point)
    }
}

pub(crate) struct PointContraction;

impl Contraction for PointContraction {
    type Value = Point3;

    fn fixed<
        const PU: usize,
        const PV: usize,
        const NU: usize,
        const NV: usize,
        const RATIONAL: bool,
    >(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Point3>> {
        contract_surface_point_fixed::<PU, PV, NU, NV, RATIONAL>(eval, surface, at_point)
    }

    fn any_degree<const N: usize>(
        eval: &Eval<'_, '_>,
        surface: &NurbsSurface,
        at_point: &SurfaceEvalPoint<'_>,
    ) -> Measure<Option<Point3>> {
        contract_surface_point::<N>(eval, surface, at_point)
    }
}

pub(crate) fn nurbs_surface_fast_in_domain_with_hint<C: Contraction>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    uv: [f64; 2],
    domain: [[f64; 2]; 2],
    placement: &Placement,
    span_hint: &mut Option<(usize, usize)>,
) -> Measure<Option<C::Value>> {
    let Some((at, rational)) = SurfaceEvalPoint::prepare(surface, uv, domain, placement, span_hint)
    else {
        return Ok(None);
    };
    dispatch_contraction::<C>(eval, surface, &at, rational)
}

#[inline]
fn dispatch_contraction<C: Contraction>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at: &SurfaceEvalPoint<'_>,
    rational: bool,
) -> Measure<Option<C::Value>> {
    let (u_degree, v_degree) = (at.u_degree, at.v_degree);
    match (u_degree, v_degree, rational) {
        (3, 3, false) => C::fixed::<3, 3, 4, 4, false>(eval, surface, at),
        (3, 3, true) => C::fixed::<3, 3, 4, 4, true>(eval, surface, at),
        (3, 2, false) => C::fixed::<3, 2, 4, 3, false>(eval, surface, at),
        (3, 2, true) => C::fixed::<3, 2, 4, 3, true>(eval, surface, at),
        (2, 3, false) => C::fixed::<2, 3, 3, 4, false>(eval, surface, at),
        (2, 3, true) => C::fixed::<2, 3, 3, 4, true>(eval, surface, at),
        (2, 2, false) => C::fixed::<2, 2, 3, 3, false>(eval, surface, at),
        (2, 2, true) => C::fixed::<2, 2, 3, 3, true>(eval, surface, at),
        (1, 3, false) => C::fixed::<1, 3, 2, 4, false>(eval, surface, at),
        (1, 3, true) => C::fixed::<1, 3, 2, 4, true>(eval, surface, at),
        (3, 1, false) => C::fixed::<3, 1, 4, 2, false>(eval, surface, at),
        (3, 1, true) => C::fixed::<3, 1, 4, 2, true>(eval, surface, at),
        (1, 2, false) => C::fixed::<1, 2, 2, 3, false>(eval, surface, at),
        (1, 2, true) => C::fixed::<1, 2, 2, 3, true>(eval, surface, at),
        (2, 1, false) => C::fixed::<2, 1, 3, 2, false>(eval, surface, at),
        (2, 1, true) => C::fixed::<2, 1, 3, 2, true>(eval, surface, at),
        (1, 1, false) => C::fixed::<1, 1, 2, 2, false>(eval, surface, at),
        (1, 1, true) => C::fixed::<1, 1, 2, 2, true>(eval, surface, at),
        (4, 4, false) => C::fixed::<4, 4, 5, 5, false>(eval, surface, at),
        (4, 4, true) => C::fixed::<4, 4, 5, 5, true>(eval, surface, at),
        (4, 3, false) => C::fixed::<4, 3, 5, 4, false>(eval, surface, at),
        (4, 3, true) => C::fixed::<4, 3, 5, 4, true>(eval, surface, at),
        (3, 4, false) => C::fixed::<3, 4, 4, 5, false>(eval, surface, at),
        (3, 4, true) => C::fixed::<3, 4, 4, 5, true>(eval, surface, at),
        (4, 2, false) => C::fixed::<4, 2, 5, 3, false>(eval, surface, at),
        (4, 2, true) => C::fixed::<4, 2, 5, 3, true>(eval, surface, at),
        (2, 4, false) => C::fixed::<2, 4, 3, 5, false>(eval, surface, at),
        (2, 4, true) => C::fixed::<2, 4, 3, 5, true>(eval, surface, at),
        (4, 1, false) => C::fixed::<4, 1, 5, 2, false>(eval, surface, at),
        (4, 1, true) => C::fixed::<4, 1, 5, 2, true>(eval, surface, at),
        (1, 4, false) => C::fixed::<1, 4, 2, 5, false>(eval, surface, at),
        (1, 4, true) => C::fixed::<1, 4, 2, 5, true>(eval, surface, at),
        (5, 5, false) => C::fixed::<5, 5, 6, 6, false>(eval, surface, at),
        (5, 5, true) => C::fixed::<5, 5, 6, 6, true>(eval, surface, at),
        (5, 4, false) => C::fixed::<5, 4, 6, 5, false>(eval, surface, at),
        (5, 4, true) => C::fixed::<5, 4, 6, 5, true>(eval, surface, at),
        (4, 5, false) => C::fixed::<4, 5, 5, 6, false>(eval, surface, at),
        (4, 5, true) => C::fixed::<4, 5, 5, 6, true>(eval, surface, at),
        (5, 3, false) => C::fixed::<5, 3, 6, 4, false>(eval, surface, at),
        (5, 3, true) => C::fixed::<5, 3, 6, 4, true>(eval, surface, at),
        (3, 5, false) => C::fixed::<3, 5, 4, 6, false>(eval, surface, at),
        (3, 5, true) => C::fixed::<3, 5, 4, 6, true>(eval, surface, at),
        (5, 2, false) => C::fixed::<5, 2, 6, 3, false>(eval, surface, at),
        (5, 2, true) => C::fixed::<5, 2, 6, 3, true>(eval, surface, at),
        (2, 5, false) => C::fixed::<2, 5, 3, 6, false>(eval, surface, at),
        (2, 5, true) => C::fixed::<2, 5, 3, 6, true>(eval, surface, at),
        (5, 1, false) => C::fixed::<5, 1, 6, 2, false>(eval, surface, at),
        (5, 1, true) => C::fixed::<5, 1, 6, 2, true>(eval, surface, at),
        (1, 5, false) => C::fixed::<1, 5, 2, 6, false>(eval, surface, at),
        (1, 5, true) => C::fixed::<1, 5, 2, 6, true>(eval, surface, at),
        _ if u_degree <= 3 && v_degree <= 3 => C::any_degree::<4>(eval, surface, at),
        _ if u_degree <= 5 && v_degree <= 5 => C::any_degree::<6>(eval, surface, at),
        _ if u_degree <= 7 && v_degree <= 7 => C::any_degree::<8>(eval, surface, at),
        _ => C::any_degree::<{ MAX_COLUMN_DEGREE + 1 }>(eval, surface, at),
    }
}

pub(crate) struct SurfaceEvalPoint<'a> {
    u_knots: &'a [f64],
    v_knots: &'a [f64],
    u_degree: usize,
    v_degree: usize,
    u_span: usize,
    v_span: usize,
    u: f64,
    v: f64,
    placement: &'a Placement,
}

impl<'a> SurfaceEvalPoint<'a> {
    fn prepare(
        surface: &'a NurbsSurface,
        [u, v]: [f64; 2],
        [u_domain, v_domain]: [[f64; 2]; 2],
        placement: &'a Placement,
        span_hint: &mut Option<(usize, usize)>,
    ) -> Option<(Self, bool)> {
        let (u, v) = (in_domain(u, u_domain)?, in_domain(v, v_domain)?);
        let u_degree = usize::try_from(surface.u_degree()).ok()?;
        let v_degree = usize::try_from(surface.v_degree()).ok()?;
        if u_degree > MAX_COLUMN_DEGREE || v_degree > MAX_COLUMN_DEGREE {
            return None;
        }
        let u_knots = surface.u_knots().as_slice();
        let v_knots = surface.v_knots().as_slice();
        let (mut u_hint, mut v_hint) = match *span_hint {
            Some((uh, vh)) => (Some(uh), Some(vh)),
            None => (None, None),
        };
        let u_span = span_with_hint(u_knots, u_degree, surface.u_count(), u, &mut u_hint)?;
        let v_span = span_with_hint(v_knots, v_degree, surface.v_count(), v, &mut v_hint)?;
        *span_hint = Some((u_span, v_span));
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        Some((
            Self {
                u_knots,
                v_knots,
                u_degree,
                v_degree,
                u_span,
                v_span,
                u,
                v,
                placement,
            },
            rational,
        ))
    }
}

#[inline]
fn finish_partials<const RATIONAL: bool>(
    point: [f64; 4],
    du_lanes: [f64; 4],
    dv_lanes: [f64; 4],
    placement: &Placement,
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
    if !eval_surface_basis_fixed::<PU, PV, NU, NV>(
        eval,
        (u_knots, v_knots),
        (u_span, v_span),
        (u, v),
        (&mut u_vals, &mut u_slopes),
        (&mut v_vals, &mut v_slopes),
    )? {
        return Ok(None);
    }
    let u_start = u_span - PU;
    let v_start = v_span - PV;
    let mut point = [0.0; 4];
    let mut du_lanes = [0.0; 4];
    let mut dv_lanes = [0.0; 4];
    let ok = match (RATIONAL, surface.pole_grid()) {
        (false, NurbsPoleGrid::Polynomial { rows }) => {
            for_each_fixed_row::<_, NU, NV>(rows, u_start, v_start, |a, cols| {
                accumulate_poly_partials_row(
                    &cols[..],
                    &v_vals,
                    &v_slopes,
                    (u_vals[a], u_slopes[a]),
                    (&mut point, &mut du_lanes, &mut dv_lanes),
                );
                true
            })
        }
        (true, NurbsPoleGrid::Rational { rows }) => {
            for_each_fixed_row::<_, NU, NV>(rows, u_start, v_start, |a, cols| {
                accumulate_rational_partials_row(
                    &cols[..],
                    &v_vals,
                    &v_slopes,
                    (u_vals[a], u_slopes[a]),
                    (&mut point, &mut du_lanes, &mut dv_lanes),
                )
            })
        }
        _ => return Ok(None),
    };
    if !ok {
        return Ok(None);
    }
    let (at, du, dv) = if RATIONAL {
        let weight = point[3];
        if !weight.is_normal() {
            return Ok(None);
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return Ok(None);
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
        return Ok(None);
    }
    if placement.class == PlacementClass::Identity {
        return Ok(Some(Partials {
            point: Point3::new(at.x + 0.0, at.y + 0.0, at.z + 0.0),
            du: Vector3::new(du.x + 0.0, du.y + 0.0, du.z + 0.0),
            dv: Vector3::new(dv.x + 0.0, dv.y + 0.0, dv.z + 0.0),
        }));
    }
    let rows = placement.transform.affine_rows();
    let map_pt = |p: Point3| {
        Point3::new(
            rows[0][0] * p.x + rows[0][1] * p.y + rows[0][2] * p.z + rows[0][3],
            rows[1][0] * p.x + rows[1][1] * p.y + rows[1][2] * p.z + rows[1][3],
            rows[2][0] * p.x + rows[2][1] * p.y + rows[2][2] * p.z + rows[2][3],
        )
    };
    let map_vec = |v: Vector3| {
        Vector3::new(
            rows[0][0] * v.x + rows[0][1] * v.y + rows[0][2] * v.z,
            rows[1][0] * v.x + rows[1][1] * v.y + rows[1][2] * v.z,
            rows[2][0] * v.x + rows[2][1] * v.y + rows[2][2] * v.z,
        )
    };
    Ok(Some(Partials {
        point: map_pt(at),
        du: map_vec(du),
        dv: map_vec(dv),
    }))
}

#[inline]
fn largest_basis_index(values: &[f64]) -> usize {
    (1..values.len()).fold(0, |best, i| {
        if values[i].abs() > values[best].abs() {
            i
        } else {
            best
        }
    })
}

struct ClampedBezierUnit {
    rem: f64,
    param: f64,
    inv: f64,
    r2: f64,
    rs2: f64,
    s2: f64,
}

#[inline]
fn clamped_bezier_unit(low: f64, high: f64, t: f64) -> Option<ClampedBezierUnit> {
    let width = high - low;
    let right = high - t;
    let left = t - low;
    if !low.is_finite()
        || !high.is_finite()
        || !right.is_finite()
        || !left.is_finite()
        || right + left != width
    {
        return None;
    }
    let (rem, param, inv) = if width == 1.0 {
        (right, left, 1.0)
    } else {
        let inv = 1.0 / width;
        if !inv.is_normal() {
            return None;
        }
        (right * inv, left * inv, inv)
    };
    if !(0.0..=1.0).contains(&rem) || !(0.0..=1.0).contains(&param) {
        return None;
    }
    let rs = rem * param;
    Some(ClampedBezierUnit {
        rem,
        param,
        inv,
        r2: rem * rem,
        rs2: rs + rs,
        s2: param * param,
    })
}

fn eval_basis_second_fixed<const N: usize, const P: usize>(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64; N],
    slopes: &mut [f64; N],
    curvs: &mut [f64; N],
) -> bool {
    let (Some(start), Some(end)) = (span.checked_sub(P), span.checked_add(P + 1)) else {
        return false;
    };
    let Some(window) = knots.get(start..=end) else {
        return false;
    };
    match P {
        0 => {
            values[0] = 1.0;
            slopes[0] = 0.0;
            curvs[0] = 0.0;
            true
        }
        1 => {
            curvs[0] = 0.0;
            curvs[1] = 0.0;
            let right0 = window[2] - t;
            let left0 = t - window[1];
            let denom = right0 + left0;
            if !right0.is_finite() || !left0.is_finite() || !denom.is_finite() {
                return false;
            }
            slopes[0] = 1.0;
            if denom == 0.0 {
                values[0] = 0.0;
                values[1] = 0.0;
            } else {
                let ratio = 1.0 / denom;
                if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                    return false;
                }
                values[0] = if right0 == 0.0 { 0.0 } else { ratio * right0 };
                values[1] = if left0 == 0.0 { 0.0 } else { ratio * left0 };
            }
            differentiate_window_const::<1>(window, slopes).is_some()
                && all_finite_pair::<2>(values, slopes)
        }
        2 if window[1] == window[2]
            && window[3] == window[4]
            && (window[3] - window[2]).is_normal()
            && (window[3] - window[2]).to_bits().trailing_zeros() >= 52 =>
        {
            let Some(u) = clamped_bezier_unit(window[2], window[3], t) else {
                return false;
            };
            let f0 = 2.0 * u.rem * u.inv;
            let f1 = 2.0 * u.param * u.inv;
            let curv = 2.0 * (u.inv * u.inv);
            *values = [0.0; N];
            values[0] = u.r2;
            values[1] = u.rs2;
            values[2] = u.s2;
            slopes[0] = -f0;
            slopes[1] = f0 - f1;
            slopes[2] = f1;
            curvs[0] = curv;
            curvs[1] = -curv - curv;
            curvs[2] = curv;
            all_finite_triple::<3>(values, slopes, curvs)
        }
        3 if window[1] == window[2]
            && window[2] == window[3]
            && window[4] == window[5]
            && window[5] == window[6]
            && (window[4] - window[3]).is_normal()
            && (window[4] - window[3]).to_bits().trailing_zeros() >= 52 =>
        {
            let Some(u) = clamped_bezier_unit(window[3], window[4], t) else {
                return false;
            };
            let f0 = 3.0 * u.r2 * u.inv;
            let f1 = 3.0 * u.rs2 * u.inv;
            let f2 = 3.0 * u.s2 * u.inv;
            let d0 = 2.0 * u.rem * u.inv;
            let d1 = 2.0 * u.param * u.inv;
            let c0 = 3.0 * (-d0) * u.inv;
            let c1 = 3.0 * (d0 - d1) * u.inv;
            let c2 = 3.0 * d1 * u.inv;
            values[0] = u.r2 * u.rem;
            values[1] = u.r2 * u.param + u.rs2 * u.rem;
            values[2] = u.rs2 * u.param + u.s2 * u.rem;
            values[3] = u.s2 * u.param;
            slopes[0] = -f0;
            slopes[1] = f0 - f1;
            slopes[2] = f1 - f2;
            slopes[3] = f2;
            curvs[0] = -c0;
            curvs[1] = c0 - c1;
            curvs[2] = c1 - c2;
            curvs[3] = c2;
            all_finite_triple::<4>(values, slopes, curvs)
        }
        _ => {
            let mut right_d = [0.0; N];
            let mut left_d = [0.0; N];
            for r in 0..P {
                let rd = window[P + 1 + r] - t;
                let ld = t - window[P - r];
                if !rd.is_finite() || !ld.is_finite() {
                    return false;
                }
                right_d[r] = rd;
                left_d[r] = ld;
            }
            values[0] = 1.0;
            if P == 2 {
                curvs[0] = 1.0;
            }
            for j in 1..=P {
                let mut saved = 0.0;
                for r in 0..j {
                    let value = values[r];
                    let right = right_d[r];
                    let left = left_d[j - 1 - r];
                    let denom = right + left;
                    if !denom.is_finite() {
                        return false;
                    }
                    let [right_term, left_term] = if value == 0.0 || denom == 0.0 {
                        [0.0; 2]
                    } else {
                        let ratio = value / denom;
                        if !ratio.is_finite() || ratio.abs() <= f64::MIN_POSITIVE {
                            return false;
                        }
                        [
                            if right == 0.0 { 0.0 } else { ratio * right },
                            if left == 0.0 { 0.0 } else { ratio * left },
                        ]
                    };
                    values[r] = saved + right_term;
                    saved = left_term;
                }
                values[j] = saved;
                if P >= 3 && j == P - 2 {
                    curvs[..=j].copy_from_slice(&values[..=j]);
                }
                if j == P - 1 {
                    slopes[..=j].copy_from_slice(&values[..=j]);
                }
            }
            let diff_ok = match P {
                2 => {
                    differentiate_window_const::<2>(window, slopes).is_some()
                        && differentiate_window_const::<1>(&window[1..], curvs).is_some()
                        && differentiate_window_const::<2>(window, curvs).is_some()
                }
                3 => {
                    differentiate_window_const::<3>(window, slopes).is_some()
                        && differentiate_window_const::<2>(&window[1..], curvs).is_some()
                        && differentiate_window_const::<3>(window, curvs).is_some()
                }
                _ => return false,
            };
            diff_ok && all_finite_triple::<N>(values, slopes, curvs)
        }
    }
}

fn contract_surface_second_fixed<
    const PU: usize,
    const PV: usize,
    const NU: usize,
    const NV: usize,
    const RATIONAL: bool,
>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
) -> Measure<Option<SecondPartials>> {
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
    let (mut u0, mut u1, mut u2) = ([0.0; NU], [0.0; NU], [0.0; NU]);
    let (mut v0, mut v1, mut v2) = ([0.0; NV], [0.0; NV], [0.0; NV]);
    if !eval_basis_second_fixed::<NU, PU>(u_knots, u_span, u, &mut u0, &mut u1, &mut u2)
        || !eval_basis_second_fixed::<NV, PV>(v_knots, v_span, v, &mut v0, &mut v1, &mut v2)
    {
        return Ok(None);
    }
    eval.charge(NU * NV + NU * (NU + 2) + NV * (NV + 2))?;
    let (u_start, v_start) = (u_span - PU, v_span - PV);
    let ref_u = largest_basis_index(&u0);
    let ref_v = largest_basis_index(&v0);
    let reference = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let p = rows[u_start + ref_u][v_start + ref_v].get();
            [p.x, p.y, p.z]
        }
        NurbsPoleGrid::Rational { rows } => {
            let p = rows[u_start + ref_u][v_start + ref_v].point.get();
            [p.x, p.y, p.z]
        }
    };
    let mut s = [[0.0; 4]; 6];
    let mut add_row = |a: usize, rv: [f64; 4], rdv: [f64; 4], rdvv: [f64; 4]| {
        let (ua, usa, uca) = (u0[a], u1[a], u2[a]);
        for l in 0..4 {
            s[0][l] += ua * rv[l];
            s[1][l] += usa * rv[l];
            s[2][l] += ua * rdv[l];
            s[3][l] += uca * rv[l];
            s[4][l] += usa * rdv[l];
            s[5][l] += ua * rdvv[l];
        }
    };
    match (RATIONAL, surface.pole_grid()) {
        (false, NurbsPoleGrid::Polynomial { rows }) => {
            for (a, row) in rows[u_start..=u_span].iter().enumerate() {
                let (mut rv, mut rdv, mut rdvv) = ([0.0; 4], [0.0; 4], [0.0; 4]);
                for (b, pole) in row[v_start..=v_span].iter().enumerate() {
                    let p = pole.get();
                    let (dx, dy, dz) = (p.x - reference[0], p.y - reference[1], p.z - reference[2]);
                    let (vb, vsb, vcb) = (v0[b], v1[b], v2[b]);
                    rv[0] += vb * dx;
                    rv[1] += vb * dy;
                    rv[2] += vb * dz;
                    rv[3] += vb;
                    rdv[0] += vsb * dx;
                    rdv[1] += vsb * dy;
                    rdv[2] += vsb * dz;
                    rdv[3] += vsb;
                    rdvv[0] += vcb * dx;
                    rdvv[1] += vcb * dy;
                    rdvv[2] += vcb * dz;
                    rdvv[3] += vcb;
                }
                add_row(a, rv, rdv, rdvv);
            }
        }
        (true, NurbsPoleGrid::Rational { rows }) => {
            for (a, row) in rows[u_start..=u_span].iter().enumerate() {
                let (mut rv, mut rdv, mut rdvv) = ([0.0; 4], [0.0; 4], [0.0; 4]);
                for (b, pole) in row[v_start..=v_span].iter().enumerate() {
                    let (p, w) = (pole.point.get(), pole.weight.get());
                    if !w.is_normal() {
                        return Ok(None);
                    }
                    let (hx, hy, hz) = (
                        (p.x - reference[0]) * w,
                        (p.y - reference[1]) * w,
                        (p.z - reference[2]) * w,
                    );
                    let (vb, vsb, vcb) = (v0[b], v1[b], v2[b]);
                    rv[0] += vb * hx;
                    rv[1] += vb * hy;
                    rv[2] += vb * hz;
                    rv[3] += vb * w;
                    rdv[0] += vsb * hx;
                    rdv[1] += vsb * hy;
                    rdv[2] += vsb * hz;
                    rdv[3] += vsb * w;
                    rdvv[0] += vcb * hx;
                    rdvv[1] += vcb * hy;
                    rdvv[2] += vcb * hz;
                    rdvv[3] += vcb * w;
                }
                add_row(a, rv, rdv, rdvv);
            }
        }
        _ => return Ok(None),
    }
    let (pt, du, dv, duu, duv, dvv) = if RATIONAL {
        let w = s[0][3];
        if !w.is_normal() {
            return Ok(None);
        }
        let inv_w = 1.0 / w;
        if !inv_w.is_normal() {
            return Ok(None);
        }
        let p_off = [s[0][0] * inv_w, s[0][1] * inv_w, s[0][2] * inv_w];
        let pt = [
            reference[0] + p_off[0],
            reference[1] + p_off[1],
            reference[2] + p_off[2],
        ];
        let wu = s[1][3];
        let wv = s[2][3];
        let u1 = [0, 1, 2].map(|l| (s[1][l] - p_off[l] * wu) * inv_w);
        let v1 = [0, 1, 2].map(|l| (s[2][l] - p_off[l] * wv) * inv_w);
        let u2 = [0, 1, 2].map(|l| (s[3][l] - p_off[l] * s[3][3] - 2.0 * wu * u1[l]) * inv_w);
        let uv =
            [0, 1, 2].map(|l| (s[4][l] - p_off[l] * s[4][3] - wu * v1[l] - wv * u1[l]) * inv_w);
        let v2 = [0, 1, 2].map(|l| (s[5][l] - p_off[l] * s[5][3] - 2.0 * wv * v1[l]) * inv_w);
        (pt, u1, v1, u2, uv, v2)
    } else {
        if !s[0][3].is_normal() {
            return Ok(None);
        }
        (
            [
                reference[0] + s[0][0],
                reference[1] + s[0][1],
                reference[2] + s[0][2],
            ],
            [s[1][0], s[1][1], s[1][2]],
            [s[2][0], s[2][1], s[2][2]],
            [s[3][0], s[3][1], s[3][2]],
            [s[4][0], s[4][1], s[4][2]],
            [s[5][0], s[5][1], s[5][2]],
        )
    };
    if ![pt, du, dv, duu, duv, dvv]
        .iter()
        .flatten()
        .all(|x| x.is_finite())
    {
        return Ok(None);
    }
    Ok(Some(SecondPartials {
        first: Partials {
            point: placement.point(Point3::new(pt[0], pt[1], pt[2])),
            du: placement.vector(Vector3::new(du[0], du[1], du[2])),
            dv: placement.vector(Vector3::new(dv[0], dv[1], dv[2])),
        },
        second: [duu, duv, dvv].map(|a| placement.vector(Vector3::new(a[0], a[1], a[2]))),
    }))
}

/// Fast binary64 NURBS second partials for degree `<= 3`, or `None` where
/// the exact evaluator should run.
pub(super) fn nurbs_surface_second_partials_fast(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    placement: &Placement,
) -> Measure<Option<SecondPartials>> {
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    if u_degree > 3 || v_degree > 3 {
        return Ok(None);
    }
    let u_knots = surface.u_knots().as_slice();
    let v_knots = surface.v_knots().as_slice();
    let (Some(u_span), Some(v_span)) = (
        span(u_knots, u_degree, surface.u_count(), u),
        span(v_knots, v_degree, surface.v_count(), v),
    ) else {
        return Ok(None);
    };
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
        (3, 3, false) => contract_surface_second_fixed::<3, 3, 4, 4, false>(eval, surface, &at),
        (3, 3, true) => contract_surface_second_fixed::<3, 3, 4, 4, true>(eval, surface, &at),
        (3, 2, false) => contract_surface_second_fixed::<3, 2, 4, 3, false>(eval, surface, &at),
        (3, 2, true) => contract_surface_second_fixed::<3, 2, 4, 3, true>(eval, surface, &at),
        (2, 3, false) => contract_surface_second_fixed::<2, 3, 3, 4, false>(eval, surface, &at),
        (2, 3, true) => contract_surface_second_fixed::<2, 3, 3, 4, true>(eval, surface, &at),
        (2, 2, false) => contract_surface_second_fixed::<2, 2, 3, 3, false>(eval, surface, &at),
        (2, 2, true) => contract_surface_second_fixed::<2, 2, 3, 3, true>(eval, surface, &at),
        (3, 1, false) => contract_surface_second_fixed::<3, 1, 4, 2, false>(eval, surface, &at),
        (3, 1, true) => contract_surface_second_fixed::<3, 1, 4, 2, true>(eval, surface, &at),
        (1, 3, false) => contract_surface_second_fixed::<1, 3, 2, 4, false>(eval, surface, &at),
        (1, 3, true) => contract_surface_second_fixed::<1, 3, 2, 4, true>(eval, surface, &at),
        (1, 1, false) => contract_surface_second_fixed::<1, 1, 2, 2, false>(eval, surface, &at),
        (1, 1, true) => contract_surface_second_fixed::<1, 1, 2, 2, true>(eval, surface, &at),
        _ => Ok(None),
    }
}

const fn fn_basis_work(degree: usize) -> usize {
    let support = degree + 1;
    let storage = if support > 4 { support } else { 0 };
    let recurrence = if degree > 1 {
        degree * (degree + 3) / 2 + 1
    } else {
        0
    };
    storage + recurrence
}

const fn fn_slope_work(degree: usize) -> usize {
    match degree {
        0 => 1,
        degree => fn_basis_work(degree - 1) + degree + 1,
    }
}

const fn fn_value_work(degree: usize) -> usize {
    let support = degree + 1;
    fn_basis_work(degree) + if support > 2 { support } else { 0 }
}

const fn fn_curvature_work(degree: usize) -> usize {
    match degree {
        0 | 1 => 0,
        degree => fn_slope_work(degree - 1) + degree + 1,
    }
}

const FN_BASIS_MIN_BITS: u64 = (1023 - 250) << 52;
const FN_BASIS_MAX_BITS: u64 = (1023 + 100) << 52;
const FN_WEIGHT_MIN_BITS: u64 = (1023 - 200) << 52;
const FN_WEIGHT_MAX_BITS: u64 = (1023 + 200) << 52;
const FN_COORD_MIN_BITS: u64 = (1023 - 200) << 52;
const FN_COORD_MAX_BITS: u64 = (1023 + 400) << 52;
const FN_ACCEPTANCE_UNIT: f64 = f64::from_bits((1023 - 13) << 52);

#[inline]
fn fn_in_basis_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (FN_BASIS_MIN_BITS..=FN_BASIS_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn fn_in_weight_range(value: f64) -> bool {
    (FN_WEIGHT_MIN_BITS..=FN_WEIGHT_MAX_BITS).contains(&value.to_bits())
}

#[inline]
fn fn_in_coord_range_or_zero(value: f64) -> bool {
    let abs_bits = value.to_bits() & 0x7fff_ffff_ffff_ffff;
    abs_bits == 0 || (FN_COORD_MIN_BITS..=FN_COORD_MAX_BITS).contains(&abs_bits)
}

#[inline]
fn fn_accepted(vectors: &[[f64; 3]], scales: &[[f64; 3]], acceptance: f64) -> bool {
    let largest = vectors
        .iter()
        .flatten()
        .fold(0.0_f64, |largest, value| largest.max(value.abs()));
    let scale = scales
        .iter()
        .flatten()
        .fold(0.0_f64, |scale, value| scale.max(*value));
    largest >= acceptance * scale
}

#[inline]
fn eval_general_bezier_second_fixed<const N: usize, const P: usize>(
    bez: DyadicBezier,
    t: f64,
    values: &mut [f64; N],
    slopes: &mut [f64; N],
    curvs: &mut [f64; N],
) -> Option<bool> {
    if !(1.0e-60..=1.0e60).contains(&bez.width) {
        return None;
    }
    let right = bez.high - t;
    let left = t - bez.low;
    if !(right.is_finite() && left.is_finite() && right >= 0.0 && left >= 0.0) {
        return None;
    }
    let rem = right * bez.inv;
    let param = left * bez.inv;
    if !(0.0..=1.0).contains(&rem) || !(0.0..=1.0).contains(&param) {
        return None;
    }
    if P == 2 {
        let r2 = rem * rem;
        let rs2 = 2.0 * rem * param;
        let s2 = param * param;
        let f0 = 2.0 * rem * bez.inv;
        let f1 = 2.0 * param * bez.inv;
        let curv = 2.0 * (bez.inv * bez.inv);
        values[..3].copy_from_slice(&[r2, rs2, s2]);
        slopes[..3].copy_from_slice(&[-f0, f0 - f1, f1]);
        curvs[..3].copy_from_slice(&[curv, -curv - curv, curv]);
        Some(all_finite_triple::<3>(values, slopes, curvs))
    } else if P == 3 {
        let r2 = rem * rem;
        let rs2 = 2.0 * rem * param;
        let s2 = param * param;
        let f0 = 3.0 * r2 * bez.inv;
        let f1 = 3.0 * rs2 * bez.inv;
        let f2 = 3.0 * s2 * bez.inv;
        let d0 = 2.0 * rem * bez.inv;
        let d1 = 2.0 * param * bez.inv;
        let c0 = 3.0 * (-d0) * bez.inv;
        let c1 = 3.0 * (d0 - d1) * bez.inv;
        let c2 = 3.0 * d1 * bez.inv;
        values[..4].copy_from_slice(&[
            r2 * rem,
            r2 * param + rs2 * rem,
            rs2 * param + s2 * rem,
            s2 * param,
        ]);
        slopes[..4].copy_from_slice(&[-f0, f0 - f1, f1 - f2, f2]);
        curvs[..4].copy_from_slice(&[-c0, c0 - c1, c1 - c2, c2]);
        Some(all_finite_triple::<4>(values, slopes, curvs))
    } else if P == 4
        && (rem.to_bits() == 0 || rem >= 1.0e-60)
        && (param.to_bits() == 0 || param >= 1.0e-60)
    {
        let q0 = rem * rem;
        let q1 = rem * param + param * rem;
        let q2 = param * param;
        let c0 = q0 * rem;
        let c1 = q0 * param + q1 * rem;
        let c2 = q1 * param + q2 * rem;
        let c3 = q2 * param;
        let r0 = c0 * bez.inv;
        let r1 = c1 * bez.inv;
        let r2 = c2 * bez.inv;
        let r3 = c3 * bez.inv;
        let d0 = 3.0 * q0 * bez.inv;
        let d1 = 3.0 * q1 * bez.inv;
        let d2 = 3.0 * q2 * bez.inv;
        let e0 = 4.0 * (0.0 - d0) * bez.inv;
        let e1 = 4.0 * (d0 - d1) * bez.inv;
        let e2 = 4.0 * (d1 - d2) * bez.inv;
        let e3 = 4.0 * (d2 - 0.0) * bez.inv;
        values[..5].copy_from_slice(&[
            c0 * rem,
            c0 * param + c1 * rem,
            c1 * param + c2 * rem,
            c2 * param + c3 * rem,
            c3 * param,
        ]);
        slopes[..5].copy_from_slice(&[
            4.0 * (0.0 - r0),
            4.0 * (r0 - r1),
            4.0 * (r1 - r2),
            4.0 * (r2 - r3),
            4.0 * (r3 - 0.0),
        ]);
        curvs[..5].copy_from_slice(&[0.0 - e0, e0 - e1, e1 - e2, e2 - e3, e3 - 0.0]);
        Some(all_finite_triple::<5>(values, slopes, curvs))
    } else {
        None
    }
}

#[inline]
fn eval_cox_de_boor_second_from_patch<const N: usize, const P: usize>(
    k: &[f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    _inv_d: &[f64; LOCAL_INV_DENOM_LEN],
    all_inv: bool,
    t: f64,
    values: &mut [f64; N],
    slopes: &mut [f64; N],
    curvs: &mut [f64; N],
) -> bool {
    const {
        assert!(P >= 2 && P <= 5);
        assert!(N == P + 1);
    }
    if !all_inv {
        return false;
    }
    let p_f64 = const { [0.0, 1.0, 2.0, 3.0, 4.0, 5.0][P] };
    let pm1_f64 = const { [0.0, 0.0, 1.0, 2.0, 3.0, 4.0][P] };
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut row = [0.0; N];
    let mut prev1 = [0.0; N];
    let mut prev2 = [0.0; N];
    row[0] = 1.0;
    for j in 1..=P {
        if j == P - 1 {
            prev2[..j].copy_from_slice(&row[..j]);
        }
        if j == P {
            prev1[..j].copy_from_slice(&row[..j]);
        }
        left[j] = t - k[P - j];
        right[j] = k[P - 1 + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let denom = right[r + 1] + left[j - r];
            if denom == 0.0 || !denom.is_finite() {
                return false;
            }
            let ratio = row[r] / denom;
            let right_term = ratio * right[r + 1];
            let left_term = ratio * left[j - r];
            row[r] = saved + right_term;
            saved = left_term;
        }
        row[j] = saved;
    }
    // Match `cadmpeg_ir::eval::basis::differentiate_window_const` bit-for-bit:
    // `k[0..2*P]` equals `window[1..=2*P]`.
    let mut rights1 = [0.0; N];
    for r in 0..P {
        let denom = k[P + r] - k[r];
        if denom == 0.0 || !denom.is_finite() {
            return false;
        }
        rights1[r] = p_f64 * prev1[r] / denom;
    }
    let mut left1 = 0.0;
    for r in 0..P {
        slopes[r] = left1 - rights1[r];
        left1 = rights1[r];
    }
    slopes[P] = left1;
    let mut rights2a = [0.0; N];
    for r in 0..P - 1 {
        let denom = k[P + r] - k[r + 1];
        if denom == 0.0 || !denom.is_finite() {
            return false;
        }
        rights2a[r] = pm1_f64 * prev2[r] / denom;
    }
    let mut tmp2 = [0.0; N];
    let mut left2a = 0.0;
    for r in 0..P - 1 {
        tmp2[r] = left2a - rights2a[r];
        left2a = rights2a[r];
    }
    tmp2[P - 1] = left2a;
    let mut rights2b = [0.0; N];
    for r in 0..P {
        let denom = k[P + r] - k[r];
        if denom == 0.0 || !denom.is_finite() {
            return false;
        }
        rights2b[r] = p_f64 * tmp2[r] / denom;
    }
    let mut left2b = 0.0;
    for r in 0..P {
        curvs[r] = left2b - rights2b[r];
        left2b = rights2b[r];
    }
    curvs[P] = left2b;
    let mut ok = true;
    for r in 0..=P {
        values[r] = row[r];
        ok &= values[r].is_finite() && slopes[r].is_finite() && curvs[r].is_finite();
    }
    ok
}

#[inline]
fn contract_surface_second_from_patch_fixed<
    const PU: usize,
    const PV: usize,
    const NU: usize,
    const NV: usize,
>(
    eval: &Eval<'_, '_>,
    patch: &LocalSurfacePatch<'_>,
    u: f64,
    v: f64,
    placement: &Placement,
    span_steps: usize,
) -> Measure<Option<SecondPartials>> {
    const {
        assert!(NU == PU + 1 && NV == PV + 1);
        assert!(PU >= 2 && PU <= 5 && PV >= 2 && PV <= 5);
    }
    let (mut u0, mut u1, mut u2) = ([0.0; NU], [0.0; NU], [0.0; NU]);
    let (mut v0, mut v1, mut v2) = ([0.0; NV], [0.0; NV], [0.0; NV]);
    let u_ok = match patch.u_bezier {
        Some(bez) => eval_general_bezier_second_fixed::<NU, PU>(bez, u, &mut u0, &mut u1, &mut u2)
            .unwrap_or(false),
        None => eval_cox_de_boor_second_from_patch::<NU, PU>(
            &patch.u_local_knots,
            &patch.u_inv_denom,
            patch.all_inv[0],
            u,
            &mut u0,
            &mut u1,
            &mut u2,
        ),
    };
    if !u_ok {
        return Ok(None);
    }
    let v_ok = match patch.v_bezier {
        Some(bez) => eval_general_bezier_second_fixed::<NV, PV>(bez, v, &mut v0, &mut v1, &mut v2)
            .unwrap_or(false),
        None => eval_cox_de_boor_second_from_patch::<NV, PV>(
            &patch.v_local_knots,
            &patch.v_inv_denom,
            patch.all_inv[1],
            v,
            &mut v0,
            &mut v1,
            &mut v2,
        ),
    };
    if !v_ok || !patch.valid {
        return Ok(None);
    }
    if u0
        .iter()
        .chain(&u1)
        .chain(&u2)
        .chain(&v0)
        .chain(&v1)
        .chain(&v2)
        .any(|&val| !fn_in_basis_range_or_zero(val))
    {
        return Ok(None);
    }
    let NurbsPoleGrid::Rational { rows } = patch.surface.pole_grid() else {
        return Ok(None);
    };
    let (Some(u_start), Some(v_start)) =
        (patch.u_span.checked_sub(PU), patch.v_span.checked_sub(PV))
    else {
        return Ok(None);
    };
    let Some(active_rows) = rows.get(u_start..=patch.u_span) else {
        return Ok(None);
    };
    for row in active_rows {
        if row.len() <= patch.v_span {
            return Ok(None);
        }
    }
    let ref_u = largest_basis_index(&u0);
    let ref_v = largest_basis_index(&v0);
    let ref_pt = active_rows[ref_u][v_start + ref_v].point.get();
    let reference = [ref_pt.x, ref_pt.y, ref_pt.z];
    let v_ab = [v0.map(f64::abs), v1.map(f64::abs), v2.map(f64::abs)];
    let mut sums = [[0.0; 4]; 6];
    let mut mags = [[0.0; 4]; 6];
    for (row_idx, row) in active_rows.iter().enumerate() {
        let mut rv = [0.0; 4];
        let mut rdv = [0.0; 4];
        let mut rdvv = [0.0; 4];
        let mut mv = [0.0; 4];
        let mut mdv = [0.0; 4];
        let mut mdvv = [0.0; 4];
        for (col_idx, pole) in row[v_start..=patch.v_span].iter().enumerate() {
            let pt_pole = pole.point.get();
            let weight = pole.weight.get();
            if !fn_in_weight_range(weight)
                || !fn_in_coord_range_or_zero(pt_pole.x)
                || !fn_in_coord_range_or_zero(pt_pole.y)
                || !fn_in_coord_range_or_zero(pt_pole.z)
            {
                return Ok(None);
            }
            let hom = [
                (pt_pole.x - reference[0]) * weight,
                (pt_pole.y - reference[1]) * weight,
                (pt_pole.z - reference[2]) * weight,
                weight,
            ];
            let mhom = [hom[0].abs(), hom[1].abs(), hom[2].abs(), weight];
            let (vb, vsb, vcb) = (v0[col_idx], v1[col_idx], v2[col_idx]);
            let (avb, avsb, avcb) = (v_ab[0][col_idx], v_ab[1][col_idx], v_ab[2][col_idx]);
            for axis in 0..4 {
                rv[axis] += vb * hom[axis];
                rdv[axis] += vsb * hom[axis];
                rdvv[axis] += vcb * hom[axis];
                mv[axis] += avb * mhom[axis];
                mdv[axis] += avsb * mhom[axis];
                mdvv[axis] += avcb * mhom[axis];
            }
        }
        let (ua, usa, uca) = (u0[row_idx], u1[row_idx], u2[row_idx]);
        let (aua, ausa, auca) = (ua.abs(), usa.abs(), uca.abs());
        for axis in 0..4 {
            sums[0][axis] += ua * rv[axis];
            sums[1][axis] += usa * rv[axis];
            sums[2][axis] += ua * rdv[axis];
            sums[3][axis] += uca * rv[axis];
            sums[4][axis] += usa * rdv[axis];
            sums[5][axis] += ua * rdvv[axis];
            mags[0][axis] += aua * mv[axis];
            mags[1][axis] += ausa * mv[axis];
            mags[2][axis] += aua * mdv[axis];
            mags[3][axis] += auca * mv[axis];
            mags[4][axis] += ausa * mdv[axis];
            mags[5][axis] += aua * mdvv[axis];
        }
    }
    let w_sum = sums[0][3];
    if !w_sum.is_normal() {
        return Ok(None);
    }
    let abs_w = w_sum.abs();
    let inv_abs_w = 1.0 / abs_w;
    if !inv_abs_w.is_normal() {
        return Ok(None);
    }
    let ws = mags[0][3];
    let scale_bound =
        |val: f64, ns: f64| (ns + val.abs() * ws) * inv_abs_w * (1.0 + 4.0 * f64::EPSILON);
    let (wu, awu, wsu) = (sums[1][3], sums[1][3].abs(), mags[1][3]);
    let (wv, awv, wsv) = (sums[2][3], sums[2][3].abs(), mags[2][3]);
    let (wuu, awuu, wsuu) = (sums[3][3], sums[3][3].abs(), mags[3][3]);
    let (wuv, awuv, wsuv) = (sums[4][3], sums[4][3].abs(), mags[4][3]);
    let (wvv, awvv, wsvv) = (sums[5][3], sums[5][3].abs(), mags[5][3]);
    let mut pt_off = [0.0; 3];
    let mut pt_sc = [0.0; 3];
    let mut du = [0.0; 3];
    let mut du_sc = [0.0; 3];
    let mut dv = [0.0; 3];
    let mut dv_sc = [0.0; 3];
    let mut duu = [0.0; 3];
    let mut duu_sc = [0.0; 3];
    let mut duv = [0.0; 3];
    let mut duv_sc = [0.0; 3];
    let mut dvv = [0.0; 3];
    let mut dvv_sc = [0.0; 3];
    for axis in 0..3 {
        let p_val = sums[0][axis] / w_sum;
        let ps = scale_bound(p_val, mags[0][axis]);
        let ap = p_val.abs();
        let u_num = sums[1][axis] - wu * p_val;
        let u_val = u_num / w_sum;
        let u_s = scale_bound(u_val, mags[1][axis] + awu * ps + wsu * ap);
        let v_num = sums[2][axis] - wv * p_val;
        let v_val = v_num / w_sum;
        let v_s = scale_bound(v_val, mags[2][axis] + awv * ps + wsv * ap);
        let (au, av) = (u_val.abs(), v_val.abs());
        let uu_num = sums[3][axis] - wuu * p_val - wu * u_val - wu * u_val;
        let uu_val = uu_num / w_sum;
        let uu_s = scale_bound(
            uu_val,
            mags[3][axis] + awuu * ps + wsuu * ap + awu * u_s + wsu * au + awu * u_s + wsu * au,
        );
        let uv_num = sums[4][axis] - wuv * p_val - wu * v_val - wv * u_val;
        let uv_val = uv_num / w_sum;
        let uv_s = scale_bound(
            uv_val,
            mags[4][axis] + awuv * ps + wsuv * ap + awu * v_s + wsu * av + awv * u_s + wsv * au,
        );
        let vv_num = sums[5][axis] - wvv * p_val - wv * v_val - wv * v_val;
        let vv_val = vv_num / w_sum;
        let vv_s = scale_bound(
            vv_val,
            mags[5][axis] + awvv * ps + wsvv * ap + awv * v_s + wsv * av + awv * v_s + wsv * av,
        );
        pt_off[axis] = p_val;
        pt_sc[axis] = ps;
        du[axis] = u_val;
        du_sc[axis] = u_s;
        dv[axis] = v_val;
        dv_sc[axis] = v_s;
        duu[axis] = uu_val;
        duu_sc[axis] = uu_s;
        duv[axis] = uv_val;
        duv_sc[axis] = uv_s;
        dvv[axis] = vv_val;
        dvv_sc[axis] = vv_s;
    }
    let pt = [
        reference[0] + pt_off[0],
        reference[1] + pt_off[1],
        reference[2] + pt_off[2],
    ];
    let Some(factor) = f64_from_index(2 * (PU + PV) + 30) else {
        return Ok(None);
    };
    let acceptance = factor * FN_ACCEPTANCE_UNIT;
    if !fn_accepted(&[pt], &[pt_sc], acceptance)
        || !fn_accepted(&[du], &[du_sc], acceptance)
        || !fn_accepted(&[dv], &[dv_sc], acceptance)
        || !fn_accepted(&[duu, duv, dvv], &[duu_sc, duv_sc, dvv_sc], acceptance)
    {
        return Ok(None);
    }
    if ![pt, du, dv, duu, duv, dvv]
        .iter()
        .flatten()
        .all(|x| x.is_finite())
    {
        return Ok(None);
    }
    // Exact M1 WorkBudget parity with `cadmpeg_ir::eval::fast_nurbs::second_partials`
    // (`value_work + slope_work + curvature_work + 6 * NU * NV * TERM_WORK`).
    let work: usize = fn_value_work(PU)
        + fn_value_work(PV)
        + fn_slope_work(PU)
        + fn_slope_work(PV)
        + fn_curvature_work(PU)
        + fn_curvature_work(PV)
        + 6 * NU * NV * 5
        + span_steps;
    eval.charge(work)?;
    if placement.class == PlacementClass::Identity {
        return Ok(Some(SecondPartials {
            first: Partials {
                point: Point3::new(pt[0] + 0.0, pt[1] + 0.0, pt[2] + 0.0),
                du: Vector3::new(du[0] + 0.0, du[1] + 0.0, du[2] + 0.0),
                dv: Vector3::new(dv[0] + 0.0, dv[1] + 0.0, dv[2] + 0.0),
            },
            second: [duu, duv, dvv].map(|a| Vector3::new(a[0] + 0.0, a[1] + 0.0, a[2] + 0.0)),
        }));
    }
    let rows = placement.transform.affine_rows();
    let map_pt = |p: [f64; 3]| {
        Point3::new(
            rows[0][0] * p[0] + rows[0][1] * p[1] + rows[0][2] * p[2] + rows[0][3],
            rows[1][0] * p[0] + rows[1][1] * p[1] + rows[1][2] * p[2] + rows[1][3],
            rows[2][0] * p[0] + rows[2][1] * p[1] + rows[2][2] * p[2] + rows[2][3],
        )
    };
    let map_vec = |v: [f64; 3]| {
        Vector3::new(
            rows[0][0] * v[0] + rows[0][1] * v[1] + rows[0][2] * v[2],
            rows[1][0] * v[0] + rows[1][1] * v[1] + rows[1][2] * v[2],
            rows[2][0] * v[0] + rows[2][1] * v[1] + rows[2][2] * v[2],
        )
    };
    Ok(Some(SecondPartials {
        first: Partials {
            point: map_pt(pt),
            du: map_vec(du),
            dv: map_vec(dv),
        },
        second: [duu, duv, dvv].map(map_vec),
    }))
}

/// Fast binary64 second partials for rational `(4, 3)`, `(3, 4)`, `(4, 4)`
/// surfaces reusing an already-populated `LocalSurfacePatch` with exact
/// `fast_nurbs` `WorkBudget` parity.
pub(super) fn nurbs_surface_second_partials_from_patch<'a>(
    eval: &Eval<'_, '_>,
    surface: &'a NurbsSurface,
    u: f64,
    v: f64,
    placement: &Placement,
    span_hint: &mut Option<(usize, usize)>,
    patch_slot: &mut Option<Box<LocalSurfacePatch<'a>>>,
) -> Measure<Option<SecondPartials>> {
    let (Ok(u_degree), Ok(v_degree)) = (
        usize::try_from(surface.u_degree()),
        usize::try_from(surface.v_degree()),
    ) else {
        return Ok(None);
    };
    if !matches!((u_degree, v_degree), (4, 2..=4) | (2..=3, 4)) {
        return Ok(None);
    }
    if !matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. }) {
        return Ok(None);
    }
    let patch = if let Some(existing) = patch_slot.as_deref() {
        if std::ptr::eq(existing.surface, surface)
            && existing.rational
            && existing.hit_u[0] <= u
            && u < existing.hit_u[1]
            && existing.hit_v[0] <= v
            && v < existing.hit_v[1]
        {
            *span_hint = Some((existing.u_span, existing.v_span));
            Some(existing)
        } else {
            None
        }
    } else {
        None
    };
    let (patch, span_steps) = match patch {
        Some(hit) => {
            let u_steps = bspline_span_steps(
                surface.u_knots().as_slice(),
                hit.u_degree,
                surface.u_count(),
                u,
                None,
            )
            .map_or(0, |(_, s)| s);
            let v_steps = bspline_span_steps(
                surface.v_knots().as_slice(),
                hit.v_degree,
                surface.v_count(),
                v,
                None,
            )
            .map_or(0, |(_, s)| s);
            (hit, u_steps + v_steps)
        }
        None => {
            let u_knots = surface.u_knots().as_slice();
            let v_knots = surface.v_knots().as_slice();
            let (Some((u_span, u_steps)), Some((v_span, v_steps))) = (
                bspline_span_steps(u_knots, u_degree, surface.u_count(), u, None),
                bspline_span_steps(v_knots, v_degree, surface.v_count(), v, None),
            ) else {
                return Ok(None);
            };
            *span_hint = Some((u_span, v_span));
            let Some(populated) = LocalSurfacePatch::populate_rational_into(
                patch_slot, surface, u_span, v_span, u_degree, v_degree,
            ) else {
                return Ok(None);
            };
            (populated, u_steps + v_steps)
        }
    };
    match (patch.u_degree, patch.v_degree) {
        (4, 3) => contract_surface_second_from_patch_fixed::<4, 3, 5, 4>(
            eval, patch, u, v, placement, span_steps,
        ),
        (3, 4) => contract_surface_second_from_patch_fixed::<3, 4, 4, 5>(
            eval, patch, u, v, placement, span_steps,
        ),
        (4, 4) => contract_surface_second_from_patch_fixed::<4, 4, 5, 5>(
            eval, patch, u, v, placement, span_steps,
        ),
        (4, 2) => contract_surface_second_from_patch_fixed::<4, 2, 5, 3>(
            eval, patch, u, v, placement, span_steps,
        ),
        (2, 4) => contract_surface_second_from_patch_fixed::<2, 4, 3, 5>(
            eval, patch, u, v, placement, span_steps,
        ),
        _ => Ok(None),
    }
}

fn contract_surface_partials<const N: usize>(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    at_point: &SurfaceEvalPoint<'_>,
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
    let work = (u_degree + 1) * (v_degree + 1)
        + (u_degree + 1) * (u_degree + 2)
        + (v_degree + 1) * (v_degree + 2);
    eval.charge(work)?;
    let mut point = [0.0; 4];
    let mut du_lanes = [0.0; 4];
    let mut dv_lanes = [0.0; 4];
    let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
    let active_rows = u_span - u_degree..=u_span;
    let active_columns = v_span - v_degree..=v_span;
    match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            for (a, row) in rows[active_rows].iter().enumerate() {
                accumulate_poly_partials_row(
                    &row[active_columns.clone()],
                    &v_vals,
                    &v_slopes,
                    (u_vals[a], u_slopes[a]),
                    (&mut point, &mut du_lanes, &mut dv_lanes),
                );
            }
        }
        NurbsPoleGrid::Rational { rows } => {
            for (a, row) in rows[active_rows].iter().enumerate() {
                if !accumulate_rational_partials_row(
                    &row[active_columns.clone()],
                    &v_vals,
                    &v_slopes,
                    (u_vals[a], u_slopes[a]),
                    (&mut point, &mut du_lanes, &mut dv_lanes),
                ) {
                    return Ok(None);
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

#[cfg(test)]
fn wrapped_into_domain(
    surface: &NurbsSurface,
    [u, v]: [f64; 2],
    [u_domain, v_domain]: [[f64; 2]; 2],
) -> [f64; 2] {
    [
        wrap_periodic(u, surface.u_periodic(), u_domain),
        wrap_periodic(v, surface.v_periodic(), v_domain),
    ]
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
    eval.charge(NU * NV + NU * NU + NV * NV)?;
    let u_start = u_span - PU;
    let v_start = v_span - PV;
    let at = match (RATIONAL, surface.pole_grid()) {
        (false, NurbsPoleGrid::Polynomial { rows }) => {
            let mut point = [0.0; 3];
            if !for_each_fixed_row::<_, NU, NV>(rows, u_start, v_start, |a, cols| {
                accumulate_poly_point_row(&cols[..], &v_vals, u_vals[a], &mut point);
                true
            }) {
                return Ok(None);
            }
            Point3::new(point[0], point[1], point[2])
        }
        (true, NurbsPoleGrid::Rational { rows }) => {
            let mut point = [0.0; 4];
            if !for_each_fixed_row::<_, NU, NV>(rows, u_start, v_start, |a, cols| {
                accumulate_rational_point_row(&cols[..], &v_vals, u_vals[a], &mut point)
            }) {
                return Ok(None);
            }
            let Some(at) = project_rational_point(point) else {
                return Ok(None);
            };
            at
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
    let work = (u_degree + 1) * (v_degree + 1)
        + (u_degree + 1) * (u_degree + 1)
        + (v_degree + 1) * (v_degree + 1);
    eval.charge(work)?;
    let active_rows = u_span - u_degree..=u_span;
    let active_columns = v_span - v_degree..=v_span;
    let at = match surface.pole_grid() {
        NurbsPoleGrid::Polynomial { rows } => {
            let mut point = [0.0; 3];
            for (a, row) in rows[active_rows].iter().enumerate() {
                accumulate_poly_point_row(
                    &row[active_columns.clone()],
                    &v_vals,
                    u_vals[a],
                    &mut point,
                );
            }
            Point3::new(point[0], point[1], point[2])
        }
        NurbsPoleGrid::Rational { rows } => {
            let mut point = [0.0; 4];
            for (a, row) in rows[active_rows].iter().enumerate() {
                if !accumulate_rational_point_row(
                    &row[active_columns.clone()],
                    &v_vals,
                    u_vals[a],
                    &mut point,
                ) {
                    return Ok(None);
                }
            }
            let Some(at) = project_rational_point(point) else {
                return Ok(None);
            };
            at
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
    let t = wrap_periodic(t, curve.periodic(), [low, high]);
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

const POWER_WEIGHT_RATIO_LIMIT: f64 = 64.0;

#[inline]
fn eval_horner_batch<const K: usize>(
    coeffs: &[[f64; 4]; 4],
    lane: usize,
    degree: usize,
    tau: &[f64; K],
) -> [f64; K] {
    let c0 = coeffs[0][lane];
    let c1 = coeffs[1][lane];
    let c2 = coeffs[2][lane];
    let c3 = coeffs[3][lane];
    let mut out = [0.0; K];
    match degree {
        1 => {
            for i in 0..K {
                out[i] = c1 * tau[i] + c0;
            }
        }
        2 => {
            for i in 0..K {
                let t = tau[i];
                out[i] = (c2 * t + c1) * t + c0;
            }
        }
        _ => {
            for i in 0..K {
                let t = tau[i];
                out[i] = ((c3 * t + c2) * t + c1) * t + c0;
            }
        }
    }
    out
}

#[inline]
fn eval_slope_batch<const K: usize>(
    coeffs: &[[f64; 4]; 3],
    lane: usize,
    degree: usize,
    tau: &[f64; K],
) -> [f64; K] {
    let c0 = coeffs[0][lane];
    let c1 = coeffs[1][lane];
    let c2 = coeffs[2][lane];
    let mut out = [0.0; K];
    match degree {
        1 => out.fill(c0),
        2 => {
            for i in 0..K {
                out[i] = c1 * tau[i] + c0;
            }
        }
        _ => {
            for i in 0..K {
                let t = tau[i];
                out[i] = (c2 * t + c1) * t + c0;
            }
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
struct SpanHeader {
    span: usize,
    usable: bool,
    low: f64,
    high: f64,
    scale: f64,
    degree: usize,
    last_span: bool,
}

impl SpanHeader {
    const fn unusable(span: usize, low: f64, high: f64, last_span: bool) -> Self {
        Self {
            span,
            usable: false,
            low,
            high,
            scale: 0.0,
            degree: 0,
            last_span,
        }
    }

    #[inline]
    fn contains(&self, t: f64) -> bool {
        t >= self.low && (t < self.high || (self.last_span && t == self.high))
    }

    fn prepare(
        knots: &[f64],
        degree_u32: u32,
        count: usize,
        span_idx: usize,
    ) -> Option<(Self, usize, SpanBasis, [f64; 3])> {
        let degree = usize::try_from(degree_u32).ok()?;
        if degree == 0 || degree > 3 {
            return None;
        }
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
        let orders = [scale, 2.0 * scale, 3.0 * scale];
        let header = Self {
            span: span_idx,
            usable: true,
            low,
            high,
            scale,
            degree,
            last_span,
        };
        Some((header, base, basis, orders))
    }
}

#[inline]
fn horner_lane_error<const D: usize>(
    degree: usize,
    point: &[[f64; D]; 4],
    along: &[[f64; D]; 3],
    lane: usize,
    p_bound: f64,
    d_bound: f64,
) -> (f64, f64) {
    let mut h_p = 0.0_f64;
    for row in point.iter().take(degree + 1) {
        h_p += row[lane].abs();
    }
    let mut h_d = 0.0_f64;
    for row in along.iter().take(degree) {
        h_d += row[lane].abs();
    }
    (
        f64::EPSILON * (8.0 * h_p + 16.0 * p_bound),
        f64::EPSILON * (8.0 * h_d + 16.0 * d_bound),
    )
}

/// Precomputed binary64 Horner power coefficients for one knot span of a
/// polynomial 2D NURBS pcurve (degree `1..=3`), guarded to stay strictly
/// within `1e-12` relative error of the exact reference evaluator (no FMA).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PcurveSpanPower {
    header: SpanHeader,
    reference: [f64; 2],
    point: [[f64; 2]; 4],
    along: [[f64; 2]; 3],
    along_bound: [f64; 2],
    point_err_floor: [f64; 2],
    bound_flags: u8,
}

impl PcurveSpanPower {
    pub(crate) fn unusable(span: usize, low: f64, high: f64, last_span: bool) -> Self {
        Self {
            header: SpanHeader::unusable(span, low, high, last_span),
            reference: [0.0; 2],
            point: [[0.0; 2]; 4],
            along: [[0.0; 2]; 3],
            along_bound: [0.0; 2],
            point_err_floor: [0.0; 2],
            bound_flags: 0,
        }
    }

    #[inline]
    pub(crate) fn contains(&self, t: f64) -> bool {
        self.header.contains(t)
    }

    const fn sample_work(&self) -> usize {
        2 * (2 * self.header.degree - 1)
    }

    pub(crate) fn of(
        nurbs: &cadmpeg_ir::geometry::pcurve::PcurveNurbs,
        span_idx: usize,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::pcurve::PcurveNurbsPoles;

        let PcurveNurbsPoles::Polynomial { points } = nurbs.pole_rows() else {
            return None;
        };
        let (header, base, basis, orders) = SpanHeader::prepare(
            nurbs.knots().as_slice(),
            nurbs.degree(),
            points.len(),
            span_idx,
        )?;
        let degree = header.degree;
        let slice = points.get(base..=span_idx)?;

        let start = slice[0].get();
        let reference = [start.u, start.v];
        let mut point = [[0.0_f64; 2]; 4];
        let mut point_bound = [0.0_f64; 2];
        let mut along_bound = [0.0_f64; 2];
        for (r, pole) in slice.iter().enumerate() {
            let row = &basis[r];
            let mut b_sum = 0.0_f64;
            for &coeff in row.iter().take(degree + 1) {
                b_sum += coeff.abs();
            }
            let p = pole.get();
            let du = p.u - reference[0];
            let dv = p.v - reference[1];
            let adu = du.abs();
            let adv = dv.abs();
            point_bound[0] += b_sum * adu;
            point_bound[1] += b_sum * adv;
            for power in 0..=degree {
                let c = row[power];
                point[power][0] += c * du;
                point[power][1] += c * dv;
            }
            for power in 0..degree {
                let cd = (orders[power] * row[power + 1]).abs();
                along_bound[0] += cd * adu;
                along_bound[1] += cd * adv;
            }
        }

        let mut along = [[0.0_f64; 2]; 3];
        for power in 0..degree {
            let order = orders[power];
            along[power][0] = order * point[power + 1][0];
            along[power][1] = order * point[power + 1][1];
        }

        let mut p_err = [0.0_f64; 2];
        let mut d_err = [0.0_f64; 2];
        let mut point_err_floor = [0.0_f64; 2];
        let mut bound_flags = 0_u8;
        for lane in 0..2 {
            (p_err[lane], d_err[lane]) = horner_lane_error(
                degree,
                &point,
                &along,
                lane,
                point_bound[lane],
                along_bound[lane],
            );
            point_err_floor[lane] = 8.0 * f64::EPSILON * reference[lane].abs() + p_err[lane];
            if p_err[lane] != 0.0 {
                bound_flags |= 1 << lane;
            }
            if d_err[lane] != 0.0 {
                bound_flags |= 1 << (lane + 2);
            }
        }

        let mut finite = reference[0].is_finite()
            && reference[1].is_finite()
            && p_err[0].is_finite()
            && p_err[1].is_finite()
            && d_err[0].is_finite()
            && d_err[1].is_finite()
            && point_err_floor[0].is_finite()
            && point_err_floor[1].is_finite();
        for row in point.iter().take(degree + 1) {
            finite &= row[0].is_finite() && row[1].is_finite();
        }
        for row in along.iter().take(degree) {
            finite &= row[0].is_finite() && row[1].is_finite();
        }
        finite.then_some(Self {
            header,
            reference,
            point,
            along,
            along_bound: d_err,
            point_err_floor,
            bound_flags,
        })
    }

    #[inline]
    pub(crate) fn sample(&self, t: f64) -> Option<([f64; 2], [f64; 2])> {
        if !self.header.usable {
            return None;
        }
        let tau = (t - self.header.low) * self.header.scale;
        let (ou, ov, du, dv) = match self.header.degree {
            1 => (
                self.point[1][0] * tau + self.point[0][0],
                self.point[1][1] * tau + self.point[0][1],
                self.along[0][0],
                self.along[0][1],
            ),
            2 => (
                (self.point[2][0] * tau + self.point[1][0]) * tau + self.point[0][0],
                (self.point[2][1] * tau + self.point[1][1]) * tau + self.point[0][1],
                self.along[1][0] * tau + self.along[0][0],
                self.along[1][1] * tau + self.along[0][1],
            ),
            _ => (
                ((self.point[3][0] * tau + self.point[2][0]) * tau + self.point[1][0]) * tau
                    + self.point[0][0],
                ((self.point[3][1] * tau + self.point[2][1]) * tau + self.point[1][1]) * tau
                    + self.point[0][1],
                (self.along[2][0] * tau + self.along[1][0]) * tau + self.along[0][0],
                (self.along[2][1] * tau + self.along[1][1]) * tau + self.along[0][1],
            ),
        };
        let [ru, rv] = self.reference;
        let u = ru + ou;
        let v = rv + ov;
        if !(u.is_finite() && v.is_finite() && du.is_finite() && dv.is_finite()) {
            return None;
        }
        let flags = self.bound_flags;
        if (flags & 1) != 0 && self.point_err_floor[0] > POWER_MAX_REL_ERR * u.abs() {
            return None;
        }
        if (flags & 2) != 0 && self.point_err_floor[1] > POWER_MAX_REL_ERR * v.abs() {
            return None;
        }
        if (flags & 4) != 0 && self.along_bound[0] > POWER_MAX_REL_ERR * du.abs() {
            return None;
        }
        if (flags & 8) != 0 && self.along_bound[1] > POWER_MAX_REL_ERR * dv.abs() {
            return None;
        }
        Some(([u, v], [du, dv]))
    }
}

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
/// Returns `Ok(None)` without charging whenever the exact fallback should run.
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
    let single_guard;
    let mut guards = [None, None, None, None];
    if depth_count == 1 {
        let Ok(guard) = eval.ctx.enter_nested("IR pcurve evaluation depth") else {
            return Ok(None);
        };
        single_guard = Some(guard);
    } else {
        if depth_count > guards.len() {
            return Ok(None);
        }
        for slot in guards.iter_mut().take(depth_count) {
            let Ok(guard) = eval.ctx.enter_nested("IR pcurve evaluation depth") else {
                return Ok(None);
            };
            *slot = Some(guard);
        }
        single_guard = None;
    }
    let need_rebuild = cache.as_ref().is_none_or(|p| !p.contains(t));
    if need_rebuild {
        let Some(span_idx) = span(knots, degree, count, t) else {
            return Ok(None);
        };
        if cache.as_ref().is_none_or(|p| p.header.span != span_idx) {
            let built = PcurveSpanPower::of(nurbs, span_idx).unwrap_or_else(|| {
                let s_low = knots.get(span_idx).copied().unwrap_or(0.0);
                let s_high = knots.get(span_idx + 1).copied().unwrap_or(0.0);
                PcurveSpanPower::unusable(span_idx, s_low, s_high, span_idx + 1 == count)
            });
            *cache = Some(built);
        }
    }
    let Some(power) = cache.as_ref().filter(|p| p.header.usable) else {
        return Ok(None);
    };
    let Some(result) = power.sample(t) else {
        return Ok(None);
    };
    eval.charge(power.sample_work())?;
    let result = if need_tangent {
        result
    } else {
        (result.0, [0.0; 2])
    };
    drop(single_guard);
    drop(guards);
    Ok(Some(result))
}

/// Precomputed binary64 Horner power coefficients for one knot span of a 3D
/// NURBS curve (degree `1..=3`), guarded to stay strictly within `1e-12`
/// relative error of the exact reference evaluator (no FMA).
#[derive(Debug, Clone, Copy)]
pub(crate) struct CurveSpanPower {
    header: SpanHeader,
    rational: bool,
    reference: [f64; 3],
    point: [[f64; 4]; 4],
    along: [[f64; 4]; 3],
    point_bound: [f64; 4],
    along_bound: [f64; 4],
    point_err_floor: [f64; 3],
    bound_flags: u8,
    min_weight: f64,
}

impl CurveSpanPower {
    pub(crate) fn unusable(span: usize, low: f64, high: f64, last_span: bool) -> Self {
        Self {
            header: SpanHeader::unusable(span, low, high, last_span),
            rational: false,
            reference: [0.0; 3],
            point: [[0.0; 4]; 4],
            along: [[0.0; 4]; 3],
            point_bound: [0.0; 4],
            along_bound: [0.0; 4],
            point_err_floor: [0.0; 3],
            bound_flags: 0,
            min_weight: 0.0,
        }
    }

    #[inline]
    pub(crate) fn contains(&self, t: f64) -> bool {
        self.header.contains(t)
    }

    pub(crate) fn of(
        curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        span_idx: usize,
    ) -> Option<Self> {
        use cadmpeg_ir::geometry::nurbs::NurbsPoles3;

        let (header, base, basis, orders) =
            SpanHeader::prepare(curve.knots(), curve.degree(), curve.pole_count(), span_idx)?;
        let degree = header.degree;

        let mut point = [[0.0_f64; 4]; 4];
        let mut point_bound = [0.0_f64; 4];
        let mut along_bound = [0.0_f64; 4];
        let (reference, rational, min_weight) = match curve.pole_rows() {
            NurbsPoles3::Polynomial { points } => {
                let slice = points.get(base..=span_idx)?;
                let start = slice[0].get();
                let reference = [start.x, start.y, start.z];
                let [rx, ry, rz] = reference;
                match degree {
                    1 => {
                        let s1 = slice[1].get();
                        let p1 = [s1.x - rx, s1.y - ry, s1.z - rz];
                        let b1 = basis[1];
                        let bs1 = b1[0].abs() + b1[1].abs();
                        let cd1 = (orders[0] * b1[1]).abs();
                        let (adx, ady, adz) = (p1[0].abs(), p1[1].abs(), p1[2].abs());
                        point_bound[0] = bs1 * adx;
                        point_bound[1] = bs1 * ady;
                        point_bound[2] = bs1 * adz;
                        along_bound[0] = cd1 * adx;
                        along_bound[1] = cd1 * ady;
                        along_bound[2] = cd1 * adz;
                        for lane in 0..3 {
                            point[0][lane] = b1[0] * p1[lane];
                            point[1][lane] = b1[1] * p1[lane];
                        }
                    }
                    2 => {
                        let (s1, s2) = (slice[1].get(), slice[2].get());
                        let d1 = [s1.x - rx, s1.y - ry, s1.z - rz];
                        let d2 = [s2.x - rx, s2.y - ry, s2.z - rz];
                        let (b1, b2) = (basis[1], basis[2]);
                        let bs1 = (b1[0].abs() + b1[1].abs()) + b1[2].abs();
                        let bs2 = (b2[0].abs() + b2[1].abs()) + b2[2].abs();
                        let cd1 = (orders[0] * b1[1]).abs() + (orders[1] * b1[2]).abs();
                        let cd2 = (orders[0] * b2[1]).abs() + (orders[1] * b2[2]).abs();
                        let (a1x, a1y, a1z) = (d1[0].abs(), d1[1].abs(), d1[2].abs());
                        let (a2x, a2y, a2z) = (d2[0].abs(), d2[1].abs(), d2[2].abs());
                        point_bound[0] = bs1 * a1x + bs2 * a2x;
                        point_bound[1] = bs1 * a1y + bs2 * a2y;
                        point_bound[2] = bs1 * a1z + bs2 * a2z;
                        along_bound[0] = cd1 * a1x + cd2 * a2x;
                        along_bound[1] = cd1 * a1y + cd2 * a2y;
                        along_bound[2] = cd1 * a1z + cd2 * a2z;
                        for power in 0..3 {
                            for lane in 0..3 {
                                point[power][lane] = b1[power] * d1[lane] + b2[power] * d2[lane];
                            }
                        }
                    }
                    3 => {
                        let (s1, s2, s3) = (slice[1].get(), slice[2].get(), slice[3].get());
                        let d1 = [s1.x - rx, s1.y - ry, s1.z - rz];
                        let d2 = [s2.x - rx, s2.y - ry, s2.z - rz];
                        let d3 = [s3.x - rx, s3.y - ry, s3.z - rz];
                        let (b1, b2, b3) = (basis[1], basis[2], basis[3]);
                        let bs1 = ((b1[0].abs() + b1[1].abs()) + b1[2].abs()) + b1[3].abs();
                        let bs2 = ((b2[0].abs() + b2[1].abs()) + b2[2].abs()) + b2[3].abs();
                        let bs3 = ((b3[0].abs() + b3[1].abs()) + b3[2].abs()) + b3[3].abs();
                        let cd1 = ((orders[0] * b1[1]).abs() + (orders[1] * b1[2]).abs())
                            + (orders[2] * b1[3]).abs();
                        let cd2 = ((orders[0] * b2[1]).abs() + (orders[1] * b2[2]).abs())
                            + (orders[2] * b2[3]).abs();
                        let cd3 = ((orders[0] * b3[1]).abs() + (orders[1] * b3[2]).abs())
                            + (orders[2] * b3[3]).abs();
                        let (a1x, a1y, a1z) = (d1[0].abs(), d1[1].abs(), d1[2].abs());
                        let (a2x, a2y, a2z) = (d2[0].abs(), d2[1].abs(), d2[2].abs());
                        let (a3x, a3y, a3z) = (d3[0].abs(), d3[1].abs(), d3[2].abs());
                        point_bound[0] = (bs1 * a1x + bs2 * a2x) + bs3 * a3x;
                        point_bound[1] = (bs1 * a1y + bs2 * a2y) + bs3 * a3y;
                        point_bound[2] = (bs1 * a1z + bs2 * a2z) + bs3 * a3z;
                        along_bound[0] = (cd1 * a1x + cd2 * a2x) + cd3 * a3x;
                        along_bound[1] = (cd1 * a1y + cd2 * a2y) + cd3 * a3y;
                        along_bound[2] = (cd1 * a1z + cd2 * a2z) + cd3 * a3z;
                        for power in 0..4 {
                            for lane in 0..3 {
                                point[power][lane] = (b1[power] * d1[lane] + b2[power] * d2[lane])
                                    + b3[power] * d3[lane];
                            }
                        }
                    }
                    _ => return None,
                }
                (reference, false, 1.0)
            }
            NurbsPoles3::Rational { points } => {
                let slice = points.get(base..=span_idx)?;
                let first = &slice[0];
                let w0 = first.weight.get();
                if !(w0 > 0.0 && w0.is_normal()) {
                    return None;
                }
                let start = first.point.get();
                let reference = [start.x, start.y, start.z];
                let mut w_min = w0;
                let mut w_max = w0;
                for (r, pole) in slice.iter().enumerate() {
                    let w = pole.weight.get();
                    if !(w > 0.0 && w.is_normal()) {
                        return None;
                    }
                    w_min = w_min.min(w);
                    w_max = w_max.max(w);
                    if w_max > POWER_WEIGHT_RATIO_LIMIT * w_min {
                        return None;
                    }
                    let row = &basis[r];
                    let p = pole.point.get();
                    let nx = w * (p.x - reference[0]);
                    let ny = w * (p.y - reference[1]);
                    let nz = w * (p.z - reference[2]);
                    let rx_scale = w * (p.x.abs() + reference[0].abs());
                    let ry_scale = w * (p.y.abs() + reference[1].abs());
                    let rz_scale = w * (p.z.abs() + reference[2].abs());
                    let sx = nx.abs() + rx_scale;
                    let sy = ny.abs() + ry_scale;
                    let sz = nz.abs() + rz_scale;
                    let (b_sum, cd_sum) = match degree {
                        1 => (row[0].abs() + row[1].abs(), (orders[0] * row[1]).abs()),
                        2 => (
                            (row[0].abs() + row[1].abs()) + row[2].abs(),
                            (orders[0] * row[1]).abs() + (orders[1] * row[2]).abs(),
                        ),
                        _ => (
                            ((row[0].abs() + row[1].abs()) + row[2].abs()) + row[3].abs(),
                            ((orders[0] * row[1]).abs() + (orders[1] * row[2]).abs())
                                + (orders[2] * row[3]).abs(),
                        ),
                    };
                    point_bound[0] += b_sum * sx;
                    point_bound[1] += b_sum * sy;
                    point_bound[2] += b_sum * sz;
                    point_bound[3] += b_sum * w;
                    along_bound[0] += cd_sum * sx;
                    along_bound[1] += cd_sum * sy;
                    along_bound[2] += cd_sum * sz;
                    along_bound[3] += cd_sum * w;
                    match degree {
                        1 => {
                            let (c0, c1) = (row[0], row[1]);
                            point[0][0] += c0 * nx;
                            point[0][1] += c0 * ny;
                            point[0][2] += c0 * nz;
                            point[0][3] += c0 * w;
                            point[1][0] += c1 * nx;
                            point[1][1] += c1 * ny;
                            point[1][2] += c1 * nz;
                            point[1][3] += c1 * w;
                        }
                        2 => {
                            for power in 0..3 {
                                let c = row[power];
                                point[power][0] += c * nx;
                                point[power][1] += c * ny;
                                point[power][2] += c * nz;
                                point[power][3] += c * w;
                            }
                        }
                        _ => {
                            for power in 0..4 {
                                let c = row[power];
                                point[power][0] += c * nx;
                                point[power][1] += c * ny;
                                point[power][2] += c * nz;
                                point[power][3] += c * w;
                            }
                        }
                    }
                }
                (reference, true, w_min)
            }
        };

        let mut along = [[0.0_f64; 4]; 3];
        for power in 0..degree {
            let order = orders[power];
            along[power][0] = order * point[power + 1][0];
            along[power][1] = order * point[power + 1][1];
            along[power][2] = order * point[power + 1][2];
            if rational {
                along[power][3] = order * point[power + 1][3];
            }
        }

        let lanes = if rational { 4 } else { 3 };
        let mut p_err = [0.0_f64; 4];
        let mut d_err = [0.0_f64; 4];
        let mut point_err_floor = [0.0_f64; 3];
        let mut bound_flags = 0_u8;
        for lane in 0..lanes {
            (p_err[lane], d_err[lane]) = horner_lane_error(
                degree,
                &point,
                &along,
                lane,
                point_bound[lane],
                along_bound[lane],
            );
            if lane < 3 {
                point_err_floor[lane] = 8.0 * f64::EPSILON * reference[lane].abs() + p_err[lane];
                if p_err[lane] != 0.0 {
                    bound_flags |= 1 << lane;
                }
                if d_err[lane] != 0.0 {
                    bound_flags |= 1 << (lane + 3);
                }
            } else if d_err[3] != 0.0 {
                bound_flags |= 1 << 6;
            }
        }

        let mut finite = reference[0].is_finite()
            && reference[1].is_finite()
            && reference[2].is_finite()
            && point_err_floor[0].is_finite()
            && point_err_floor[1].is_finite()
            && point_err_floor[2].is_finite();
        for lane in 0..lanes {
            finite &= p_err[lane].is_finite() && d_err[lane].is_finite();
        }
        for row in point.iter().take(degree + 1) {
            for &val in row.iter().take(lanes) {
                finite &= val.is_finite();
            }
        }
        for row in along.iter().take(degree) {
            for &val in row.iter().take(lanes) {
                finite &= val.is_finite();
            }
        }
        finite.then_some(Self {
            header,
            rational,
            reference,
            point,
            along,
            point_bound: p_err,
            along_bound: d_err,
            point_err_floor,
            bound_flags,
            min_weight,
        })
    }

    #[inline]
    pub(crate) fn span_index(&self) -> usize {
        self.header.span
    }

    #[inline]
    pub(crate) fn is_usable(&self) -> bool {
        self.header.usable
    }

    #[inline]
    pub(crate) fn sample_point_local(&self, t: f64) -> Option<(Point3, f64)> {
        if !self.header.usable {
            return None;
        }
        let tau = (t - self.header.low) * self.header.scale;
        let deg = self.header.degree;
        let horner = |lane: usize| match deg {
            1 => self.point[1][lane] * tau + self.point[0][lane],
            2 => (self.point[2][lane] * tau + self.point[1][lane]) * tau + self.point[0][lane],
            _ => {
                ((self.point[3][lane] * tau + self.point[2][lane]) * tau + self.point[1][lane])
                    * tau
                    + self.point[0][lane]
            }
        };
        let [rx, ry, rz] = self.reference;
        let flags = self.bound_flags;
        if !self.rational {
            let x = rx + horner(0);
            let y = ry + horner(1);
            let z = rz + horner(2);
            if !(x.is_finite() && y.is_finite() && z.is_finite()) {
                return None;
            }
            if (flags & 1) != 0 && self.point_err_floor[0] > POWER_MAX_REL_ERR * x.abs() {
                return None;
            }
            if (flags & 2) != 0 && self.point_err_floor[1] > POWER_MAX_REL_ERR * y.abs() {
                return None;
            }
            if (flags & 4) != 0 && self.point_err_floor[2] > POWER_MAX_REL_ERR * z.abs() {
                return None;
            }
            let err_l1 =
                (self.point_err_floor[0] + self.point_err_floor[1]) + self.point_err_floor[2];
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
            if (flags & (1 << axis)) != 0 && err > POWER_MAX_REL_ERR * val.abs() {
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
        if !self.header.usable {
            return None;
        }
        let mut tau = [0.0; K];
        for i in 0..K {
            tau[i] = (xs[i] - self.header.low) * self.header.scale;
        }
        let deg = self.header.degree;
        let horner_lane =
            |lane: usize| -> [f64; K] { eval_horner_batch(&self.point, lane, deg, &tau) };
        let slope_lane =
            |lane: usize| -> [f64; K] { eval_slope_batch(&self.along, lane, deg, &tau) };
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
        if !self.header.usable {
            return None;
        }
        let tau = (t - self.header.low) * self.header.scale;
        let [rx, ry, rz] = self.reference;
        let flags = self.bound_flags;
        let pts = &self.point;
        let alg = &self.along;
        if !self.rational {
            let (x, y, z, dx, dy, dz) = match self.header.degree {
                1 => (
                    rx + (pts[1][0] * tau + pts[0][0]),
                    ry + (pts[1][1] * tau + pts[0][1]),
                    rz + (pts[1][2] * tau + pts[0][2]),
                    alg[0][0],
                    alg[0][1],
                    alg[0][2],
                ),
                2 => (
                    rx + ((pts[2][0] * tau + pts[1][0]) * tau + pts[0][0]),
                    ry + ((pts[2][1] * tau + pts[1][1]) * tau + pts[0][1]),
                    rz + ((pts[2][2] * tau + pts[1][2]) * tau + pts[0][2]),
                    alg[1][0] * tau + alg[0][0],
                    alg[1][1] * tau + alg[0][1],
                    alg[1][2] * tau + alg[0][2],
                ),
                _ => (
                    rx + (((pts[3][0] * tau + pts[2][0]) * tau + pts[1][0]) * tau + pts[0][0]),
                    ry + (((pts[3][1] * tau + pts[2][1]) * tau + pts[1][1]) * tau + pts[0][1]),
                    rz + (((pts[3][2] * tau + pts[2][2]) * tau + pts[1][2]) * tau + pts[0][2]),
                    (alg[2][0] * tau + alg[1][0]) * tau + alg[0][0],
                    (alg[2][1] * tau + alg[1][1]) * tau + alg[0][1],
                    (alg[2][2] * tau + alg[1][2]) * tau + alg[0][2],
                ),
            };
            if !(x.is_finite()
                && y.is_finite()
                && z.is_finite()
                && dx.is_finite()
                && dy.is_finite()
                && dz.is_finite())
            {
                return None;
            }
            if flags != 0 {
                if (flags & 1) != 0 && self.point_err_floor[0] > POWER_MAX_REL_ERR * x.abs() {
                    return None;
                }
                if (flags & 2) != 0 && self.point_err_floor[1] > POWER_MAX_REL_ERR * y.abs() {
                    return None;
                }
                if (flags & 4) != 0 && self.point_err_floor[2] > POWER_MAX_REL_ERR * z.abs() {
                    return None;
                }
                if (flags & 8) != 0 && self.along_bound[0] > POWER_MAX_REL_ERR * dx.abs() {
                    return None;
                }
                if (flags & 16) != 0 && self.along_bound[1] > POWER_MAX_REL_ERR * dy.abs() {
                    return None;
                }
                if (flags & 32) != 0 && self.along_bound[2] > POWER_MAX_REL_ERR * dz.abs() {
                    return None;
                }
            }
            return Some((Point3::new(x, y, z), Vector3::new(dx, dy, dz)));
        }
        let (hx, hy, hz, weight, ax, ay, az, wd) = match self.header.degree {
            1 => (
                pts[1][0] * tau + pts[0][0],
                pts[1][1] * tau + pts[0][1],
                pts[1][2] * tau + pts[0][2],
                pts[1][3] * tau + pts[0][3],
                alg[0][0],
                alg[0][1],
                alg[0][2],
                alg[0][3],
            ),
            2 => (
                (pts[2][0] * tau + pts[1][0]) * tau + pts[0][0],
                (pts[2][1] * tau + pts[1][1]) * tau + pts[0][1],
                (pts[2][2] * tau + pts[1][2]) * tau + pts[0][2],
                (pts[2][3] * tau + pts[1][3]) * tau + pts[0][3],
                alg[1][0] * tau + alg[0][0],
                alg[1][1] * tau + alg[0][1],
                alg[1][2] * tau + alg[0][2],
                alg[1][3] * tau + alg[0][3],
            ),
            _ => (
                ((pts[3][0] * tau + pts[2][0]) * tau + pts[1][0]) * tau + pts[0][0],
                ((pts[3][1] * tau + pts[2][1]) * tau + pts[1][1]) * tau + pts[0][1],
                ((pts[3][2] * tau + pts[2][2]) * tau + pts[1][2]) * tau + pts[0][2],
                ((pts[3][3] * tau + pts[2][3]) * tau + pts[1][3]) * tau + pts[0][3],
                (alg[2][0] * tau + alg[1][0]) * tau + alg[0][0],
                (alg[2][1] * tau + alg[1][1]) * tau + alg[0][1],
                (alg[2][2] * tau + alg[1][2]) * tau + alg[0][2],
                (alg[2][3] * tau + alg[1][3]) * tau + alg[0][3],
            ),
        };
        if !(weight.is_normal() && weight >= 0.5 * self.min_weight) {
            return None;
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return None;
        }
        let ox = hx * inv_w;
        let oy = hy * inv_w;
        let oz = hz * inv_w;
        let px = rx + ox;
        let py = ry + oy;
        let pz = rz + oz;
        let dx = (ax - ox * wd) * inv_w;
        let dy = (ay - oy * wd) * inv_w;
        let dz = (az - oz * wd) * inv_w;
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
            if (flags & (1 << axis)) != 0 {
                let err = 8.0 * f64::EPSILON * ref_val.abs()
                    + (self.point_bound[axis] + off.abs() * self.point_bound[3]) * inv_w;
                if err > POWER_MAX_REL_ERR * val.abs() {
                    return None;
                }
            }
        }
        let has_dw = (flags & 64) != 0;
        for (axis, (dval, off)) in [(dx, ox), (dy, oy), (dz, oz)].into_iter().enumerate() {
            if has_dw || (flags & (1 << (axis + 3))) != 0 {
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

    #[inline]
    pub(crate) fn sample_second_local(&self, t: f64) -> Option<Vector3> {
        if !self.header.usable {
            return None;
        }
        if !self.rational && self.header.degree <= 1 {
            return Some(Vector3::new(0.0, 0.0, 0.0));
        }
        let tau = (t - self.header.low) * self.header.scale;
        let second_lane = |lane: usize| {
            self.header.scale * (2.0 * self.along[2][lane] * tau + self.along[1][lane])
        };
        if !self.rational {
            let d2 = Vector3::new(second_lane(0), second_lane(1), second_lane(2));
            return (d2.x.is_finite() && d2.y.is_finite() && d2.z.is_finite()).then_some(d2);
        }
        let horner = |lane: usize| {
            ((self.point[3][lane] * tau + self.point[2][lane]) * tau + self.point[1][lane]) * tau
                + self.point[0][lane]
        };
        let slope = |lane: usize| {
            (self.along[2][lane] * tau + self.along[1][lane]) * tau + self.along[0][lane]
        };
        let weight = horner(3);
        if !(weight.is_normal() && weight >= 0.5 * self.min_weight) {
            return None;
        }
        let inv_w = 1.0 / weight;
        if !inv_w.is_normal() {
            return None;
        }
        let p_off = [horner(0) * inv_w, horner(1) * inv_w, horner(2) * inv_w];
        let w1 = slope(3);
        let w2 = second_lane(3);
        let d1 = [0, 1, 2].map(|l| (slope(l) - w1 * p_off[l]) * inv_w);
        let d2 = [0, 1, 2].map(|l| (second_lane(l) - 2.0 * w1 * d1[l] - w2 * p_off[l]) * inv_w);
        d2.iter()
            .all(|v| v.is_finite())
            .then_some(Vector3::new(d2[0], d2[1], d2[2]))
    }
}

pub(crate) const CURVE_SPAN_CACHE_LIMIT: usize = 512;
const UNINDEXED_DIRECT_SLOTS: usize = 64;

/// Compact inline power cache for a single-span degree-1 polynomial NURBS
/// curve, avoiding heap allocation and `OnceLock` overhead.
#[derive(Debug, Clone, Copy)]
pub(crate) struct LinearCurveSpan {
    low: f64,
    high: f64,
    scale: f64,
    reference: [f64; 3],
    delta: [f64; 3],
    tangent: [f64; 3],
    point_err_floor: [f64; 3],
    along_bound: [f64; 3],
    bound_flags: u8,
}

impl LinearCurveSpan {
    fn try_from_single_linear(curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve) -> Option<Self> {
        use cadmpeg_ir::geometry::nurbs::NurbsPoles3;

        let NurbsPoles3::Polynomial { points } = curve.pole_rows() else {
            return None;
        };
        if points.len() != 2 {
            return None;
        }
        let knots = curve.knots();
        if knots.len() < 4 {
            return None;
        }
        let low = *knots.get(1)?;
        let high = *knots.get(2)?;
        let in_range = |value: f64| {
            value == 0.0 || (SPAN_POWER_RANGE[0]..=SPAN_POWER_RANGE[1]).contains(&value.abs())
        };
        let width = high - low;
        if !(low.is_finite()
            && high.is_finite()
            && in_range(low)
            && in_range(high)
            && width > 0.0
            && in_range(width))
        {
            return None;
        }
        let scale = 1.0 / width;
        if !scale.is_normal() {
            return None;
        }
        let s0 = points[0].get();
        let s1 = points[1].get();
        let reference = [s0.x, s0.y, s0.z];
        let delta = [
            s1.x - reference[0],
            s1.y - reference[1],
            s1.z - reference[2],
        ];
        let tangent = [scale * delta[0], scale * delta[1], scale * delta[2]];
        let scale_abs = scale.abs();
        let mut point_err_floor = [0.0; 3];
        let mut along_bound = [0.0; 3];
        let mut bound_flags = 0_u8;
        for lane in 0..3 {
            let ad = delta[lane].abs();
            let p_err = f64::EPSILON * (8.0 * ad + 16.0 * ad);
            let d_err = f64::EPSILON * (8.0 * tangent[lane].abs() + 16.0 * (scale_abs * ad));
            let floor = 8.0 * f64::EPSILON * reference[lane].abs() + p_err;
            if !(reference[lane].is_finite()
                && delta[lane].is_finite()
                && tangent[lane].is_finite()
                && p_err.is_finite()
                && d_err.is_finite()
                && floor.is_finite())
                || (delta[lane] != 0.0 && (tangent[lane] == 0.0 || p_err == 0.0 || d_err == 0.0))
            {
                return None;
            }
            point_err_floor[lane] = floor;
            along_bound[lane] = d_err;
            if p_err != 0.0 {
                bound_flags |= 1 << lane;
            }
            if d_err != 0.0 {
                bound_flags |= 1 << (lane + 3);
            }
        }
        Some(Self {
            low,
            high,
            scale,
            reference,
            delta,
            tangent,
            point_err_floor,
            along_bound,
            bound_flags,
        })
    }

    #[inline]
    fn sample_local(&self, t: f64) -> Option<(Point3, Vector3)> {
        let tau = (t - self.low) * self.scale;
        let x = self.reference[0] + (self.delta[0] * tau + 0.0);
        let y = self.reference[1] + (self.delta[1] * tau + 0.0);
        let z = self.reference[2] + (self.delta[2] * tau + 0.0);
        let [dx, dy, dz] = self.tangent;
        if !(x.is_finite() && y.is_finite() && z.is_finite()) {
            return None;
        }
        let flags = self.bound_flags;
        if flags != 0 {
            if (flags & 1) != 0 && self.point_err_floor[0] > POWER_MAX_REL_ERR * x.abs() {
                return None;
            }
            if (flags & 2) != 0 && self.point_err_floor[1] > POWER_MAX_REL_ERR * y.abs() {
                return None;
            }
            if (flags & 4) != 0 && self.point_err_floor[2] > POWER_MAX_REL_ERR * z.abs() {
                return None;
            }
            if (flags & 8) != 0 && self.along_bound[0] > POWER_MAX_REL_ERR * dx.abs() {
                return None;
            }
            if (flags & 16) != 0 && self.along_bound[1] > POWER_MAX_REL_ERR * dy.abs() {
                return None;
            }
            if (flags & 32) != 0 && self.along_bound[2] > POWER_MAX_REL_ERR * dz.abs() {
                return None;
            }
        }
        Some((Point3::new(x, y, z), Vector3::new(dx, dy, dz)))
    }

    #[inline]
    fn sample_speeds_batch<const K: usize>(&self, placement: Placement) -> Option<[f64; K]> {
        let [dx, dy, dz] = self.tangent;
        for (axis, dval) in [dx, dy, dz].into_iter().enumerate() {
            if self.along_bound[axis] != 0.0
                && self.along_bound[axis] > POWER_MAX_REL_ERR * dval.abs()
            {
                return None;
            }
        }
        let speed = placement.vector(Vector3::new(dx, dy, dz)).norm();
        speed.is_finite().then_some([speed; K])
    }
}

#[derive(Debug)]
pub(crate) enum CurveSpanCache {
    None,
    Linear(LinearCurveSpan),
    Single(std::sync::OnceLock<Box<CurveSpanPower>>),
    Table {
        slots: Box<[std::sync::OnceLock<Box<CurveSpanPower>>]>,
        last_span: std::sync::atomic::AtomicUsize,
    },
    Unindexed {
        slots: Box<[std::sync::OnceLock<Box<CurveSpanPower>>]>,
        last_span: std::sync::atomic::AtomicUsize,
    },
}

fn clone_span_slots(
    slots: &[std::sync::OnceLock<Box<CurveSpanPower>>],
) -> Box<[std::sync::OnceLock<Box<CurveSpanPower>>]> {
    slots
        .iter()
        .map(|cell| match cell.get() {
            Some(power) => std::sync::OnceLock::from(power.clone()),
            None => std::sync::OnceLock::new(),
        })
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

impl Clone for CurveSpanCache {
    fn clone(&self) -> Self {
        match self {
            Self::None => Self::None,
            Self::Linear(linear) => Self::Linear(*linear),
            Self::Single(cell) => match cell.get() {
                Some(power) => Self::Single(std::sync::OnceLock::from(power.clone())),
                None => Self::Single(std::sync::OnceLock::new()),
            },
            Self::Table { slots, last_span } => Self::Table {
                slots: clone_span_slots(slots),
                last_span: std::sync::atomic::AtomicUsize::new(
                    last_span.load(std::sync::atomic::Ordering::Relaxed),
                ),
            },
            Self::Unindexed { slots, last_span } => Self::Unindexed {
                slots: clone_span_slots(slots),
                last_span: std::sync::atomic::AtomicUsize::new(
                    last_span.load(std::sync::atomic::Ordering::Relaxed),
                ),
            },
        }
    }
}

impl CurveSpanCache {
    pub(crate) fn for_nurbs(curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve) -> Self {
        let Ok(degree) = usize::try_from(curve.degree()) else {
            return Self::None;
        };
        if !(1..=3).contains(&degree) {
            return Self::None;
        }
        let count = curve.pole_count();
        let Some(span_count) = count.checked_sub(degree) else {
            return Self::None;
        };
        match span_count {
            0 => Self::None,
            1 => {
                if degree == 1 {
                    if let Some(linear) = LinearCurveSpan::try_from_single_linear(curve) {
                        return Self::Linear(linear);
                    }
                }
                Self::Single(std::sync::OnceLock::new())
            }
            2..=CURVE_SPAN_CACHE_LIMIT => {
                let slots = (0..span_count)
                    .map(|_| std::sync::OnceLock::new())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                Self::Table {
                    slots,
                    last_span: std::sync::atomic::AtomicUsize::new(degree),
                }
            }
            _ => {
                let slots = (0..UNINDEXED_DIRECT_SLOTS)
                    .map(|_| std::sync::OnceLock::new())
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                Self::Unindexed {
                    slots,
                    last_span: std::sync::atomic::AtomicUsize::new(degree),
                }
            }
        }
    }

    #[inline]
    fn build_span(
        curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        span_idx: usize,
    ) -> CurveSpanPower {
        let knots = curve.knots();
        let count = curve.pole_count();
        let low = knots.get(span_idx).copied().unwrap_or(0.0);
        let high = knots.get(span_idx + 1).copied().unwrap_or(0.0);
        CurveSpanPower::of(curve, span_idx)
            .unwrap_or_else(|| CurveSpanPower::unusable(span_idx, low, high, span_idx + 1 == count))
    }

    #[cold]
    #[inline(never)]
    fn init_span_boxed(
        curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        span_idx: usize,
    ) -> Box<CurveSpanPower> {
        Box::new(Self::build_span(curve, span_idx))
    }

    #[inline]
    fn with_span<R>(
        &self,
        curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
        degree: usize,
        span_idx: usize,
        local: &mut Option<CurveSpanPower>,
        f: impl FnOnce(&CurveSpanPower) -> R,
    ) -> Option<R> {
        match self {
            Self::None | Self::Linear(_) => None,
            Self::Single(cell) => {
                if span_idx != degree {
                    return None;
                }
                let power = cell.get_or_init(|| Self::init_span_boxed(curve, degree));
                Some(f(power))
            }
            Self::Table { slots, last_span } => {
                let slot = slots.get(span_idx.checked_sub(degree)?)?;
                let power = slot.get_or_init(|| Self::init_span_boxed(curve, span_idx));
                last_span.store(span_idx, std::sync::atomic::Ordering::Relaxed);
                Some(f(power))
            }
            Self::Unindexed { slots, last_span } => {
                if let Some(power) = local.as_ref().filter(|power| power.header.span == span_idx) {
                    last_span.store(span_idx, std::sync::atomic::Ordering::Relaxed);
                    return Some(f(power));
                }
                let slot = &slots[span_idx & (UNINDEXED_DIRECT_SLOTS - 1)];
                let cached = slot.get_or_init(|| Self::init_span_boxed(curve, span_idx));
                last_span.store(span_idx, std::sync::atomic::Ordering::Relaxed);
                if cached.header.span == span_idx {
                    return Some(f(cached));
                }
                *local = Some(Self::build_span(curve, span_idx));
                local.as_ref().map(f)
            }
        }
    }
}

fn cached_cubic_domain<'a>(
    curve: &'a cadmpeg_ir::geometry::nurbs::NurbsCurve,
    cache: &CurveSpanCache,
) -> Option<(usize, &'a [f64], usize, f64, f64)> {
    if matches!(cache, CurveSpanCache::None) {
        return None;
    }
    let degree = usize::try_from(curve.degree()).ok()?;
    if !(1..=3).contains(&degree) {
        return None;
    }
    let knots = curve.knots();
    let count = curve.pole_count();
    let low = knots.get(degree).copied()?;
    let high = knots.get(count).copied()?;
    Some((degree, knots, count, low, high))
}

fn with_cached_batch_span<const K: usize, T>(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    xs: &[f64; K],
    cache: &CurveSpanCache,
    local: &mut Option<CurveSpanPower>,
    sample: impl FnOnce(&CurveSpanPower) -> Option<T>,
) -> Measure<Option<T>> {
    if K == 0 {
        return Ok(None);
    }
    let Some((degree, knots, count, low, high)) = cached_cubic_domain(curve, cache) else {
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
    let sampled = cache
        .with_span(curve, degree, span_idx, local, |power| {
            power.header.usable.then(|| sample(power)).flatten()
        })
        .flatten();
    let Some(out) = sampled else {
        return Ok(None);
    };
    eval.charge(batch_work)?;
    Ok(Some(out))
}

/// Fast binary64 curve second derivative reusing `cache`, or `None` where the
/// exact evaluator should run.
pub(crate) fn nurbs_curve_second_derivative_cached(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    t: f64,
    placement: Placement,
    cache: &CurveSpanCache,
    local: &mut Option<CurveSpanPower>,
) -> Measure<Option<Vector3>> {
    if let CurveSpanCache::Linear(linear) = cache {
        let t_eval = if curve.periodic() && !(linear.low..=linear.high).contains(&t) {
            linear.low + (t - linear.low).rem_euclid(linear.high - linear.low)
        } else {
            t
        };
        if !(linear.low..=linear.high).contains(&t_eval) {
            return Ok(None);
        }
        eval.charge(2)?;
        return Ok(Some(placement.vector(Vector3::new(0.0, 0.0, 0.0))));
    }
    let Some((degree, knots, count, low, high)) = cached_cubic_domain(curve, cache) else {
        return Ok(None);
    };
    let t_eval = if curve.periodic() && !(low..=high).contains(&t) {
        low + (t - low).rem_euclid(high - low)
    } else {
        t
    };
    if !(low..=high).contains(&t_eval) {
        return Ok(None);
    }
    let Some(span_idx) = span(knots, degree, count, t_eval) else {
        return Ok(None);
    };
    let sampled = cache
        .with_span(curve, degree, span_idx, local, |power| {
            power
                .header
                .usable
                .then(|| power.sample_second_local(t_eval))
                .flatten()
                .map(|d2| (d2, power.header.degree))
        })
        .flatten();
    if let Some((d2, power_degree)) = sampled {
        eval.charge(power_degree * (power_degree + 1))?;
        return Ok(Some(placement.vector(d2)));
    }
    Ok(None)
}

/// Fast binary64 point and first derivative for a NURBS curve using `cache`
/// for degree `1..=3`, falling back to [`nurbs_curve_point_and_tangent_fast`]
/// when unavailable or guarded out.
#[inline]
pub(crate) fn nurbs_curve_point_and_tangent_cached(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    t: f64,
    placement: &Placement,
    cache: &CurveSpanCache,
    local: &mut Option<CurveSpanPower>,
) -> Measure<Option<(Point3, Vector3)>> {
    if let CurveSpanCache::Linear(linear) = cache {
        let t_eval = wrap_periodic(t, curve.periodic(), [linear.low, linear.high]);
        if (linear.low..=linear.high).contains(&t_eval) {
            if let Some((at, tangent)) = linear.sample_local(t_eval) {
                eval.charge(6)?;
                return Ok(Some((placement.point(at), placement.vector(tangent))));
            }
        }
        return nurbs_curve_point_and_tangent_fast(eval, curve, t, *placement);
    }
    if !matches!(cache, CurveSpanCache::None) {
        if let Ok(degree) = usize::try_from(curve.degree()) {
            if (1..=3).contains(&degree) {
                let knots = curve.knots();
                let count = curve.pole_count();
                if let (Some(low), Some(high)) =
                    (knots.get(degree).copied(), knots.get(count).copied())
                {
                    let t_eval = wrap_periodic(t, curve.periodic(), [low, high]);
                    if (low..=high).contains(&t_eval) {
                        let sampled = match cache {
                            CurveSpanCache::Single(cell) => {
                                let power = cell
                                    .get_or_init(|| CurveSpanCache::init_span_boxed(curve, degree));
                                (power.contains(t_eval) && power.header.usable)
                                    .then(|| power.sample_local(t_eval))
                                    .flatten()
                                    .map(|val| (val, power.header.degree))
                            }
                            CurveSpanCache::Table { slots, last_span } => {
                                let hinted = last_span.load(std::sync::atomic::Ordering::Relaxed);
                                let span_idx = if degree <= hinted
                                    && hinted < count
                                    && knots[hinted] <= t_eval
                                    && (t_eval < knots[hinted + 1]
                                        || (hinted + 1 == count
                                            && knots[hinted] < knots[hinted + 1]
                                            && t_eval == knots[hinted + 1]))
                                {
                                    Some(hinted)
                                } else {
                                    let found = span(knots, degree, count, t_eval);
                                    if let Some(idx) = found {
                                        last_span.store(idx, std::sync::atomic::Ordering::Relaxed);
                                    }
                                    found
                                };
                                span_idx.and_then(|idx| {
                                    let slot = slots.get(idx.checked_sub(degree)?)?;
                                    let power = slot.get_or_init(|| {
                                        CurveSpanCache::init_span_boxed(curve, idx)
                                    });
                                    power
                                        .header
                                        .usable
                                        .then(|| power.sample_local(t_eval))
                                        .flatten()
                                        .map(|val| (val, power.header.degree))
                                })
                            }
                            CurveSpanCache::Unindexed { slots, last_span } => {
                                if let Some(power) = local.as_ref().filter(|p| p.contains(t_eval)) {
                                    power
                                        .header
                                        .usable
                                        .then(|| power.sample_local(t_eval))
                                        .flatten()
                                        .map(|val| (val, power.header.degree))
                                } else {
                                    let hinted =
                                        last_span.load(std::sync::atomic::Ordering::Relaxed);
                                    let span_idx = if degree <= hinted
                                        && hinted < count
                                        && knots[hinted] <= t_eval
                                        && (t_eval < knots[hinted + 1]
                                            || (hinted + 1 == count
                                                && knots[hinted] < knots[hinted + 1]
                                                && t_eval == knots[hinted + 1]))
                                    {
                                        Some(hinted)
                                    } else {
                                        let found = span(knots, degree, count, t_eval);
                                        if let Some(idx) = found {
                                            last_span
                                                .store(idx, std::sync::atomic::Ordering::Relaxed);
                                        }
                                        found
                                    };
                                    span_idx.and_then(|idx| {
                                        let slot = &slots[idx & (UNINDEXED_DIRECT_SLOTS - 1)];
                                        let cached = slot.get_or_init(|| {
                                            CurveSpanCache::init_span_boxed(curve, idx)
                                        });
                                        if cached.header.span == idx {
                                            return cached
                                                .header
                                                .usable
                                                .then(|| cached.sample_local(t_eval))
                                                .flatten()
                                                .map(|val| (val, cached.header.degree));
                                        }
                                        *local = Some(CurveSpanCache::build_span(curve, idx));
                                        local.as_ref().filter(|p| p.header.usable).and_then(|p| {
                                            p.sample_local(t_eval).map(|val| (val, p.header.degree))
                                        })
                                    })
                                }
                            }
                            _ => span(knots, degree, count, t_eval)
                                .and_then(|span_idx| {
                                    cache.with_span(curve, degree, span_idx, local, |power| {
                                        power
                                            .header
                                            .usable
                                            .then(|| power.sample_local(t_eval))
                                            .flatten()
                                            .map(|val| (val, power.header.degree))
                                    })
                                })
                                .flatten(),
                        };
                        if let Some(((at, tangent), power_degree)) = sampled {
                            eval.charge((power_degree + 1) * (power_degree + 2))?;
                            return Ok(Some((placement.point(at), placement.vector(tangent))));
                        }
                    }
                }
            }
        }
    }
    nurbs_curve_point_and_tangent_fast(eval, curve, t, *placement)
}

#[cfg(test)]
pub(crate) fn nurbs_curve_points_and_tangents_batch_cached<const K: usize>(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    xs: &[f64; K],
    placement: Placement,
    cache: &CurveSpanCache,
    local: &mut Option<CurveSpanPower>,
) -> Measure<Option<[(Point3, Vector3); K]>> {
    if matches!(cache, CurveSpanCache::None) || K == 0 {
        return Ok(None);
    }
    if let CurveSpanCache::Linear(linear) = cache {
        let in_domain = xs
            .iter()
            .all(|&t| t.is_finite() && t >= linear.low && t <= linear.high)
            && (xs[K - 1] < linear.high || (xs[0] == xs[K - 1] && xs[0] == linear.high));
        if !in_domain {
            return Ok(None);
        }
        let batch_work = K * 6;
        if eval.work.remaining() < batch_work {
            return Ok(None);
        }
        let mut out = [(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 0.0)); K];
        for (slot, &t) in out.iter_mut().zip(xs) {
            let Some((at, tangent)) = linear.sample_local(t) else {
                return Ok(None);
            };
            *slot = (placement.point(at), placement.vector(tangent));
        }
        eval.charge(batch_work)?;
        return Ok(Some(out));
    }
    with_cached_batch_span(eval, curve, xs, cache, local, |power| {
        let mut out = [(Point3::new(0.0, 0.0, 0.0), Vector3::new(0.0, 0.0, 0.0)); K];
        for (slot, &t) in out.iter_mut().zip(xs) {
            let (at, tangent) = power.sample_local(t)?;
            *slot = (placement.point(at), placement.vector(tangent));
        }
        Some(out)
    })
}

pub(crate) fn nurbs_curve_speeds_batch_cached<const K: usize>(
    eval: &Eval<'_, '_>,
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    xs: &[f64; K],
    placement: Placement,
    cache: &CurveSpanCache,
) -> Measure<Option<[f64; K]>> {
    if matches!(cache, CurveSpanCache::None) || K == 0 {
        return Ok(None);
    }
    if let CurveSpanCache::Linear(linear) = cache {
        let in_domain = xs
            .iter()
            .all(|&t| t.is_finite() && t >= linear.low && t <= linear.high)
            && (xs[K - 1] < linear.high || (xs[0] == xs[K - 1] && xs[0] == linear.high));
        if !in_domain {
            return Ok(None);
        }
        let batch_work = K * 6;
        if eval.work.remaining() < batch_work {
            return Ok(None);
        }
        let Some(speeds) = linear.sample_speeds_batch::<K>(placement) else {
            return Ok(None);
        };
        eval.charge(batch_work)?;
        return Ok(Some(speeds));
    }
    let mut local = None;
    with_cached_batch_span(eval, curve, xs, cache, &mut local, |power| {
        power.sample_speeds_batch(xs, placement)
    })
}

pub(crate) fn curve_knot_span(knots: &[f64], degree: usize, count: usize, t: f64) -> Option<usize> {
    span(knots, degree, count, t)
}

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
        2 => basis_degree_2(knots, span, t, values, slopes),
        3 => basis_degree_3(knots, span, t, values, slopes),
        4 => eval_basis_fixed::<5, 4>(knots, span, t, values, slopes),
        5 => basis_order::<6, 5>(knots, span, t, values, slopes),
        _ => basis_sized_impl::<{ MAX_COLUMN_DEGREE + 1 }, true>(
            knots, degree, span, t, values, slopes,
        ),
    }
}

#[inline]
fn basis_degree_2(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    let Some(start) = span.checked_sub(1) else {
        return false;
    };
    let Some(k) = knots.get(start..=span + 2) else {
        return false;
    };
    if k.len() != 4 || values.len() < 3 || slopes.len() < 3 {
        return false;
    }
    let left1 = t - k[1];
    let right1 = k[2] - t;
    let d10 = right1 + left1;
    let r0 = if d10 == 0.0 { 0.0 } else { 1.0 / d10 };
    let a0 = right1 * r0;
    let a1 = left1 * r0;
    let left2 = t - k[0];
    let right2 = k[3] - t;
    let d20 = right1 + left2;
    let d21 = right2 + left1;
    let q0 = if d20 == 0.0 { 0.0 } else { a0 / d20 };
    let q1 = if d21 == 0.0 { 0.0 } else { a1 / d21 };
    let v0 = right1 * q0;
    let saved0 = left2 * q0;
    let v1 = saved0 + right2 * q1;
    let v2 = left1 * q1;
    let s0 = 2.0 * (0.0 - q0);
    let s1 = 2.0 * (q0 - q1);
    let s2 = 2.0 * (q1 - 0.0);
    values[0] = v0;
    values[1] = v1;
    values[2] = v2;
    slopes[0] = s0;
    slopes[1] = s1;
    slopes[2] = s2;
    all_finite_pair::<3>(values, slopes)
}

#[inline]
fn basis_degree_3(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    let Some(start) = span.checked_sub(2) else {
        return false;
    };
    let Some(k) = knots.get(start..=span + 3) else {
        return false;
    };
    if k.len() != 6 || values.len() < 4 || slopes.len() < 4 {
        return false;
    }
    let left1 = t - k[2];
    let right1 = k[3] - t;
    let d10 = right1 + left1;
    let r0 = if d10 == 0.0 { 0.0 } else { 1.0 / d10 };
    let a0 = right1 * r0;
    let a1 = left1 * r0;
    let left2 = t - k[1];
    let right2 = k[4] - t;
    let d20 = right1 + left2;
    let d21 = right2 + left1;
    let p0 = if d20 == 0.0 { 0.0 } else { a0 / d20 };
    let p1 = if d21 == 0.0 { 0.0 } else { a1 / d21 };
    let b0 = right1 * p0;
    let sv20 = left2 * p0;
    let b1 = sv20 + right2 * p1;
    let b2 = left1 * p1;
    let left3 = t - k[0];
    let right3 = k[5] - t;
    let d30 = right1 + left3;
    let d31 = right2 + left2;
    let d32 = right3 + left1;
    let q0 = if d30 == 0.0 { 0.0 } else { b0 / d30 };
    let q1 = if d31 == 0.0 { 0.0 } else { b1 / d31 };
    let q2 = if d32 == 0.0 { 0.0 } else { b2 / d32 };
    let v0 = right1 * q0;
    let sv30 = left3 * q0;
    let v1 = sv30 + right2 * q1;
    let sv31 = left2 * q1;
    let v2 = sv31 + right3 * q2;
    let v3 = left1 * q2;
    let s0 = 3.0 * (0.0 - q0);
    let s1 = 3.0 * (q0 - q1);
    let s2 = 3.0 * (q1 - q2);
    let s3 = 3.0 * (q2 - 0.0);
    values[0] = v0;
    values[1] = v1;
    values[2] = v2;
    values[3] = v3;
    slopes[0] = s0;
    slopes[1] = s1;
    slopes[2] = s2;
    slopes[3] = s3;
    all_finite_pair::<4>(values, slopes)
}

#[inline]
fn all_finite_pair<const N: usize>(a: &[f64], b: &[f64]) -> bool {
    let mut ok = true;
    for i in 0..N {
        ok &= a[i].is_finite() && b[i].is_finite();
    }
    ok
}

#[inline]
fn all_finite_triple<const N: usize>(a: &[f64], b: &[f64], c: &[f64]) -> bool {
    let mut ok = true;
    for i in 0..N {
        ok &= a[i].is_finite() && b[i].is_finite() && c[i].is_finite();
    }
    ok
}

#[inline]
fn eval_dyadic_bezier_fixed<const N: usize, const P: usize>(
    bez: DyadicBezier,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> Option<bool> {
    let right = bez.high - t;
    let left = t - bez.low;
    if !(right.is_finite() && left.is_finite() && right + left == bez.width) {
        return None;
    }
    let rem = right * bez.inv;
    let param = left * bez.inv;
    if P == 2 {
        let r2 = rem * rem;
        let rs2 = 2.0 * rem * param;
        let s2 = param * param;
        let f0 = 2.0 * rem * bez.inv;
        let f1 = 2.0 * param * bez.inv;
        values[..3].copy_from_slice(&[r2, rs2, s2]);
        slopes[..3].copy_from_slice(&[-f0, f0 - f1, f1]);
        Some(all_finite_pair::<3>(values, slopes))
    } else if P == 3 {
        let r2 = rem * rem;
        let rs2 = 2.0 * rem * param;
        let s2 = param * param;
        let f0 = 3.0 * r2 * bez.inv;
        let f1 = 3.0 * rs2 * bez.inv;
        let f2 = 3.0 * s2 * bez.inv;
        values[..4].copy_from_slice(&[
            r2 * rem,
            r2 * param + rs2 * rem,
            rs2 * param + s2 * rem,
            s2 * param,
        ]);
        slopes[..4].copy_from_slice(&[-f0, f0 - f1, f1 - f2, f2]);
        Some(all_finite_pair::<4>(values, slopes))
    } else if P == 4
        && (rem.to_bits() == 0 || rem >= 1.0e-60)
        && (param.to_bits() == 0 || param >= 1.0e-60)
    {
        let q0 = rem * rem;
        let q1 = rem * param + param * rem;
        let q2 = param * param;
        let c0 = q0 * rem;
        let c1 = q0 * param + q1 * rem;
        let c2 = q1 * param + q2 * rem;
        let c3 = q2 * param;
        let r0 = c0 * bez.inv;
        let r1 = c1 * bez.inv;
        let r2 = c2 * bez.inv;
        let r3 = c3 * bez.inv;
        values[..5].copy_from_slice(&[
            c0 * rem,
            c0 * param + c1 * rem,
            c1 * param + c2 * rem,
            c2 * param + c3 * rem,
            c3 * param,
        ]);
        slopes[..5].copy_from_slice(&[
            4.0 * (0.0 - r0),
            4.0 * (r0 - r1),
            4.0 * (r1 - r2),
            4.0 * (r2 - r3),
            4.0 * (r3 - 0.0),
        ]);
        Some(all_finite_pair::<5>(values, slopes))
    } else {
        None
    }
}

#[inline]
fn eval_bezier_basis_from_patch_fixed<const N: usize, const P: usize>(
    bezier: Option<DyadicBezier>,
    k: &[f64; 2 * LOCAL_PATCH_MAX_DEGREE],
    inv_denom: &[f64; LOCAL_INV_DENOM_LEN],
    all_inv: bool,
    t: f64,
    values: &mut [f64; N],
    slopes: &mut [f64; N],
) -> bool {
    const {
        assert!(P >= 1 && P <= 5);
        assert!(N == P + 1);
    }
    if P == 1 {
        let left1 = t - k[0];
        let right1 = k[1] - t;
        let denom = right1 + left1;
        let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
        values[0] = right1 * ratio;
        values[1] = left1 * ratio;
        slopes[0] = -ratio;
        slopes[1] = ratio;
        return values[0].is_finite() && values[1].is_finite() && ratio.is_finite();
    }
    if let Some(bez) = bezier {
        if let Some(ok) = eval_dyadic_bezier_fixed::<N, P>(bez, t, values, slopes) {
            return ok;
        }
    }
    let p_f64 = const { [0.0, 1.0, 2.0, 3.0, 4.0, 5.0][P] };
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut ratios = [0.0; N];
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..P {
        left[j] = t - k[P - j];
        right[j] = k[P - 1 + j] - t;
        let base = tri_offset(j, 0);
        if all_inv {
            for r in 0..j {
                ratios[r] = row[r] * inv_denom[base + r];
            }
        } else {
            for r in 0..j {
                let inv = inv_denom[base + r];
                ratios[r] = if inv == 0.0 {
                    let denominator = right[r + 1] + left[j - r];
                    if denominator == 0.0 {
                        0.0
                    } else {
                        row[r] / denominator
                    }
                } else {
                    row[r] * inv
                };
            }
        }
        let mut saved = 0.0;
        for r in 0..j {
            let ratio = ratios[r];
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    left[P] = t - k[0];
    right[P] = k[2 * P - 1] - t;
    let base_p = tri_offset(P, 0);
    if all_inv {
        for r in 0..P {
            ratios[r] = row[r] * inv_denom[base_p + r];
        }
    } else {
        for r in 0..P {
            let inv = inv_denom[base_p + r];
            ratios[r] = if inv == 0.0 {
                let denominator = right[r + 1] + left[P - r];
                if denominator == 0.0 {
                    0.0
                } else {
                    row[r] / denominator
                }
            } else {
                row[r] * inv
            };
        }
    }
    let mut saved = 0.0;
    for r in 0..P {
        let ratio = ratios[r];
        row[r] = saved + right[r + 1] * ratio;
        saved = left[P - r] * ratio;
    }
    row[P] = saved;
    let mut ok = true;
    for r in 0..=P {
        values[r] = row[r];
        let rising = if r >= 1 { ratios[r - 1] } else { 0.0 };
        let falling = if r < P { ratios[r] } else { 0.0 };
        slopes[r] = p_f64 * (rising - falling);
        ok &= values[r].is_finite() && slopes[r].is_finite();
    }
    ok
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
        return basis_degree_1(knots, span, t, values, slopes);
    }
    if P == 2 || P == 3 || P == 4 {
        if let Some(bez) = DyadicBezier::detect(knots, span, P) {
            if let Some(ok) = eval_dyadic_bezier_fixed::<N, P>(bez, t, values, slopes) {
                return ok;
            }
        }
    }
    basis_order::<N, P>(knots, span, t, values, slopes)
}

#[inline]
fn basis_degree_1_values_and_ratio(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
) -> Option<f64> {
    let left1 = t - knots[span];
    let right1 = knots[span + 1] - t;
    let denom = right1 + left1;
    let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
    values[0] = right1 * ratio;
    values[1] = left1 * ratio;
    (values[0].is_finite() && values[1].is_finite()).then_some(ratio)
}

#[inline]
fn basis_degree_1(
    knots: &[f64],
    span: usize,
    t: f64,
    values: &mut [f64],
    slopes: &mut [f64],
) -> bool {
    let Some(ratio) = basis_degree_1_values_and_ratio(knots, span, t, values) else {
        return false;
    };
    slopes[0] = -ratio;
    slopes[1] = ratio;
    ratio.is_finite()
}

#[inline]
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
    let Some(k) = knots.get(span + 1 - P..=span + P) else {
        return false;
    };
    if k.len() != 2 * P {
        return false;
    }
    let (Some(values), Some(slopes)) = (values.get_mut(..N), slopes.get_mut(..N)) else {
        return false;
    };
    let mut left = [0.0; N];
    let mut right = [0.0; N];
    let mut ratios = [0.0; N];
    let mut row = [0.0; N];
    row[0] = 1.0;
    for j in 1..P {
        left[j] = t - k[P - j];
        right[j] = k[P - 1 + j] - t;
        for r in 0..j {
            let denominator = right[r + 1] + left[j - r];
            ratios[r] = if denominator == 0.0 {
                0.0
            } else {
                row[r] / denominator
            };
        }
        let mut saved = 0.0;
        for r in 0..j {
            let ratio = ratios[r];
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    left[P] = t - k[0];
    right[P] = k[2 * P - 1] - t;
    for r in 0..P {
        let denominator = right[r + 1] + left[P - r];
        ratios[r] = if denominator == 0.0 {
            0.0
        } else {
            row[r] / denominator
        };
    }
    let mut saved = 0.0;
    for r in 0..P {
        let ratio = ratios[r];
        row[r] = saved + right[r + 1] * ratio;
        saved = left[P - r] * ratio;
    }
    row[P] = saved;
    let mut ok = true;
    for r in 0..=P {
        values[r] = row[r];
        let rising = if r >= 1 { ratios[r - 1] } else { 0.0 };
        let falling = if r < P { ratios[r] } else { 0.0 };
        slopes[r] = p_f64 * (rising - falling);
        ok &= values[r].is_finite() && slopes[r].is_finite();
    }
    ok
}

#[inline]
fn basis_sized_impl<const N: usize, const SLOPES: bool>(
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
            if SLOPES && j == p {
                last_ratios[r] = ratio;
            }
            row[r] = saved + right[r + 1] * ratio;
            saved = left[j - r] * ratio;
        }
        row[j] = saved;
    }
    let scale = if SLOPES {
        let Some(scale) = f64_from_index(p) else {
            return false;
        };
        scale
    } else {
        0.0
    };
    for r in 0..=p {
        values[r] = row[r];
        if !values[r].is_finite() {
            return false;
        }
        if SLOPES {
            slopes[r] = if p == 0 {
                0.0
            } else {
                let rising = if r >= 1 { last_ratios[r - 1] } else { 0.0 };
                let falling = if r < p { last_ratios[r] } else { 0.0 };
                scale * (rising - falling)
            };
            if !slopes[r].is_finite() {
                return false;
            }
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
        basis_degree_1_values_and_ratio(knots, span, t, values).is_some()
    } else {
        basis_values_order::<N, P>(knots, span, t, values)
    }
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
        1 => basis_degree_1_values_and_ratio(knots, span, t, values).is_some(),
        2 => basis_values_order::<3, 2>(knots, span, t, values),
        3 => basis_values_order::<4, 3>(knots, span, t, values),
        4 => basis_values_order::<5, 4>(knots, span, t, values),
        5 => basis_values_order::<6, 5>(knots, span, t, values),
        _ => basis_sized_impl::<{ MAX_COLUMN_DEGREE + 1 }, false>(
            knots,
            degree,
            span,
            t,
            values,
            &mut [],
        ),
    }
}

#[inline]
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
    let Some(k) = knots.get(span + 1 - P..=span + P) else {
        return false;
    };
    if k.len() != 2 * P {
        return false;
    }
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
    use crate::cached_values::Placement;
    use crate::canonical::surface::{Chart, NurbsChart};
    use crate::context::Eval;
    use crate::test_support::builders::{service_context, Builder};
    use cadmpeg_ir::math::{Point3, Vector3};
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
            let mut controls = super::Controls::new_zeroed(count);
            let mut across = super::Controls::new_zeroed(count);
            for (dst_c, dst_a) in controls
                .as_mut_slice()
                .iter_mut()
                .zip(across.as_mut_slice().iter_mut())
            {
                let weight = if rational { 0.3 + 2.0 * unit() } else { 1.0 };
                let mut lanes = [0.0, 0.0, 0.0, weight];
                for lane in &mut lanes[..3] {
                    *lane = (offset + 4.0 * unit() - 2.0) * weight;
                }
                *dst_c = lanes;
                let weight = if rational { unit() - 0.5 } else { 0.0 };
                *dst_a = [unit() - 0.5, unit() - 0.5, unit() - 0.5, weight];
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
                placement: &placement,
                weight_floor: 0.0,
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
                assert!(column.isoline().is_some());
                for s in [0.0, 0.31, 0.6, 0.94, 0.9, 0.6, 0.59, 0.31, 1.0] {
                    let before = slice.remaining();
                    let fast = column.partials(&eval, s).unwrap();
                    let used = before - slice.remaining();
                    column.isoline().unwrap().last_span.set(None);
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
                                None,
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
        let mut controls = super::Controls::new_zeroed(4);
        let mut across = super::Controls::new_zeroed(4);
        for ((dst_c, dst_a), t) in controls
            .as_mut_slice()
            .iter_mut()
            .zip(across.as_mut_slice().iter_mut())
            .zip([0.0, 0.5, 0.5, 1.0])
        {
            *dst_c = [t, 0.0, 3.0, 1.0];
            *dst_a = [0.0, 1.0, t / 8.0, 0.0];
        }
        let identity = Placement::identity();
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
            placement: &identity,
            weight_floor: 0.0,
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
        iso.across.as_mut_slice()[3][3] = 1.0;
        assert!(AffineColumn { isoline: &iso }.area(0.25, 1.0).is_none());
    }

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
    fn const_degree_basis_and_isoline_zero_ulp() {
        use super::{
            basis, basis_order, basis_sized_impl, basis_values_only, basis_values_order,
            contract_surface_partials, contract_surface_partials_fixed, f64_from_index,
            nurbs_surface_fast_in_domain_with_hint, span, Isoline, PartialsContraction,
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
                    assert!(basis_sized_impl::<{ MAX_COLUMN_DEGREE + 1 }, true>(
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
                    assert!(basis_sized_impl::<{ MAX_COLUMN_DEGREE + 1 }, false>(
                        &knots,
                        p,
                        s,
                        t,
                        &mut ref_only,
                        &mut [],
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
                            placement: &placement,
                        };
                        let generic = contract_surface_partials::<{ MAX_COLUMN_DEGREE + 1 }>(
                            &eval, &surface, &at,
                        )
                        .unwrap()
                        .unwrap();
                        let fixed = match (pu, pv, rational) {
                            (3, 3, false) => contract_surface_partials_fixed::<3, 3, 4, 4, false>(
                                &eval, &surface, &at,
                            ),
                            (3, 3, true) => contract_surface_partials_fixed::<3, 3, 4, 4, true>(
                                &eval, &surface, &at,
                            ),
                            (3, 2, false) => contract_surface_partials_fixed::<3, 2, 4, 3, false>(
                                &eval, &surface, &at,
                            ),
                            (3, 2, true) => contract_surface_partials_fixed::<3, 2, 4, 3, true>(
                                &eval, &surface, &at,
                            ),
                            (2, 3, false) => contract_surface_partials_fixed::<2, 3, 3, 4, false>(
                                &eval, &surface, &at,
                            ),
                            (2, 3, true) => contract_surface_partials_fixed::<2, 3, 3, 4, true>(
                                &eval, &surface, &at,
                            ),
                            (2, 2, false) => contract_surface_partials_fixed::<2, 2, 3, 3, false>(
                                &eval, &surface, &at,
                            ),
                            (2, 2, true) => contract_surface_partials_fixed::<2, 2, 3, 3, true>(
                                &eval, &surface, &at,
                            ),
                            (1, 3, false) => contract_surface_partials_fixed::<1, 3, 2, 4, false>(
                                &eval, &surface, &at,
                            ),
                            (1, 3, true) => contract_surface_partials_fixed::<1, 3, 2, 4, true>(
                                &eval, &surface, &at,
                            ),
                            (3, 1, false) => contract_surface_partials_fixed::<3, 1, 4, 2, false>(
                                &eval, &surface, &at,
                            ),
                            (3, 1, true) => contract_surface_partials_fixed::<3, 1, 4, 2, true>(
                                &eval, &surface, &at,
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
                        let via_hint =
                            nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                                &eval,
                                &surface,
                                [u, v],
                                [u_dom, v_dom],
                                &placement,
                                &mut hint,
                            )
                            .unwrap()
                            .unwrap();
                        assert_eq!(via_hint.point.x.to_bits(), generic.point.x.to_bits());
                        assert_eq!(via_hint.du.y.to_bits(), generic.du.y.to_bits());
                        assert_eq!(via_hint.dv.z.to_bits(), generic.dv.z.to_bits());

                        for offset_distance in [None, Some(0.5)] {
                            let iso = Isoline::new(
                                &eval,
                                &surface,
                                u,
                                [u_dom, v_dom],
                                &placement,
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
    fn pcurve_span_power_within_1e12_and_charges_less_than_the_exact_evaluator() {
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
            (
                "constant_u",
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
                    .expect("constant_u"),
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
                    assert!(
                        0 < consumed_fast && consumed_fast <= consumed_ref,
                        "{label} t={t}: fast charge {consumed_fast}, ref charge {consumed_ref}"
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
                    let fast_uv = pcurve_fast_eval(&eval, geometry, t, false, &mut cache)
                        .expect("fast uv")
                        .expect("fast uv hit")
                        .0;
                    let ref_uv = eval
                        .work
                        .evaluate(&ctx, |admission| pcurve_uv(admission, geometry, t))
                        .expect("ref uv")
                        .get();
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
        ];
        for geom in &fallback_cases {
            let mut fb_cache = None;
            let before_fb = eval.work.slice().consumed();
            assert!(pcurve_fast_eval(&eval, geom, 0.25, true, &mut fb_cache)
                .expect("fb ok")
                .is_none());
            assert_eq!(eval.work.slice().consumed(), before_fb);
        }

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

        let pass_tight = PassAllowance::with_limits(1 << 26, 1, 1 << 20);
        let slice_tight = pass_tight.face_slice();
        let eval_tight = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice_tight,
        };
        pcurve_fast_eval(&eval_tight, &cases[2].1, 0.5, true, &mut None)
            .expect_err("the slice cannot pay the sample");
        assert!(slice_tight.exhausted());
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
            let cache = super::CurveSpanCache::for_nurbs(curve);
            for placement in [Placement::identity(), placed] {
                let mut local = None;
                for &t in &[0.0, 0.1, 0.25, 0.39, 0.45, 0.7, 0.95, 1.0] {
                    let before_c = eval.work.slice().consumed();
                    let (cp, ct) = nurbs_curve_point_and_tangent_cached(
                        &eval, curve, t, &placement, &cache, &mut local,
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
        let translated_cache = super::CurveSpanCache::for_nurbs(&translated_rat_curve);
        let mut local = None;
        let (tcp, tct) = nurbs_curve_point_and_tangent_cached(
            &eval,
            &translated_rat_curve,
            0.25,
            &Placement::identity(),
            &translated_cache,
            &mut local,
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

        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &ir.geometry.surfaces[0].geometry
        else {
            panic!("nurbs");
        };
        let chart = Chart::Nurbs(NurbsChart::new(surface, placed).expect("chart"));
        let column = Column::new(&eval, &chart, 0.3).expect("column");
        let isoline = column.isoline().expect("isoline");
        let span_idx = isoline.span_for_interval(0.05, 0.40).expect("span");
        let power = SpanPower::of(isoline, span_idx).expect("power");
        let xs15 = crate::quadrature::gauss_kronrod_nodes(0.05, 0.40);
        let (pts, alongs, acrosses) = power.sample_batch(&xs15, true, true).expect("batch15");
        let norms_fast = power
            .sample_normals_norm(&xs15, true, true)
            .expect("rational norms fast");
        for i in 0..15 {
            let Some((sp, sa, sc)) = power.sample(xs15[i], true, true) else {
                panic!("scalar");
            };
            assert_eq!(pts[i].x.to_bits(), sp.x.to_bits());
            assert_eq!(pts[i].y.to_bits(), sp.y.to_bits());
            assert_eq!(pts[i].z.to_bits(), sp.z.to_bits());
            assert_eq!(alongs[i].x.to_bits(), sa.x.to_bits());
            assert_eq!(alongs[i].y.to_bits(), sa.y.to_bits());
            assert_eq!(alongs[i].z.to_bits(), sa.z.to_bits());
            assert_eq!(acrosses[i].x.to_bits(), sc.x.to_bits());
            assert_eq!(acrosses[i].y.to_bits(), sc.y.to_bits());
            assert_eq!(acrosses[i].z.to_bits(), sc.z.to_bits());
            let ref_norm = super::fast_cross_norm(alongs[i], acrosses[i])
                .unwrap_or_else(|| alongs[i].cross(acrosses[i]).norm());
            assert_eq!(norms_fast[i].to_bits(), ref_norm.to_bits());
        }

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
                let Some((sp, sa, sc)) = power.sample(all_xs[i], true, true) else {
                    panic!("scalar");
                };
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
            let sub_iso = sub.isoline().unwrap();
            assert_eq!(
                charge_full - charge_sub,
                4 * (sub_iso.pole_count - sub_iso.controls.len())
            );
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
            let outside = sub.partials(&eval, 0.1).unwrap();
            let expected_outside = full.partials(&eval, 0.1).unwrap();
            assert!(rel_err(outside.point.x, expected_outside.point.x) <= 1.0e-12);
        }
    }
}

#[cfg(test)]
mod batch_curve_tests {
    use super::*;

    #[test]
    fn curve_span_power_degrees_1_2_3_and_batch_match_scalar() {
        use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};

        let ctx = crate::test_support::builders::service_context();
        let ir = cadmpeg_ir::CadIr::empty();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = crate::budget::PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let rel_err = |a: f64, b: f64| (a - b).abs() / a.abs().max(b.abs()).max(1.0);
        let curves = [
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::Polynomial {
                    points: vec![Point3::new(0.0, 1.0, 2.0), Point3::new(3.0, 5.0, 8.0)],
                },
                false,
            )
            .unwrap(),
            NurbsCurve::new(
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                NurbsPoles3::Polynomial {
                    points: vec![
                        Point3::new(0.0, 0.0, 0.0),
                        Point3::new(1.5, 2.5, 0.5),
                        Point3::new(4.0, 1.0, 3.0),
                    ],
                },
                false,
            )
            .unwrap(),
            NurbsCurve::new(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 2.0],
                NurbsPoles3::Rational {
                    points: vec![
                        WeightedPole3 {
                            point: Point3::new(0.0, 0.0, 0.0),
                            weight: cadmpeg_ir::scalar::NonZeroReal::new(1.0).unwrap(),
                        },
                        WeightedPole3 {
                            point: Point3::new(10.0, 12.0, 8.0),
                            weight: cadmpeg_ir::scalar::NonZeroReal::new(1.05).unwrap(),
                        },
                        WeightedPole3 {
                            point: Point3::new(22.0, 25.0, 18.0),
                            weight: cadmpeg_ir::scalar::NonZeroReal::new(0.95).unwrap(),
                        },
                        WeightedPole3 {
                            point: Point3::new(36.0, 40.0, 30.0),
                            weight: cadmpeg_ir::scalar::NonZeroReal::new(1.02).unwrap(),
                        },
                        WeightedPole3 {
                            point: Point3::new(50.0, 55.0, 42.0),
                            weight: cadmpeg_ir::scalar::NonZeroReal::new(1.0).unwrap(),
                        },
                    ],
                },
                false,
            )
            .unwrap(),
        ];
        let xs = [0.15, 0.25, 0.35, 0.45];
        for (idx, curve) in curves.iter().enumerate() {
            let cache = super::CurveSpanCache::for_nurbs(curve);
            let mut local = None;
            let batch = super::nurbs_curve_points_and_tangents_batch_cached(
                &eval,
                curve,
                &xs,
                Placement::identity(),
                &cache,
                &mut local,
            )
            .unwrap()
            .unwrap_or_else(|| panic!("batch returned None for curve idx={idx}"));
            for (i, &t) in xs.iter().enumerate() {
                let (wp, wt) = super::nurbs_curve_point_and_tangent_cached(
                    &eval,
                    curve,
                    t,
                    &Placement::identity(),
                    &cache,
                    &mut local,
                )
                .unwrap()
                .expect("scalar");
                assert_eq!(batch[i].0.x.to_bits(), wp.x.to_bits());
                assert_eq!(batch[i].0.y.to_bits(), wp.y.to_bits());
                assert_eq!(batch[i].0.z.to_bits(), wp.z.to_bits());
                assert_eq!(batch[i].1.x.to_bits(), wt.x.to_bits());
                assert_eq!(batch[i].1.y.to_bits(), wt.y.to_bits());
                assert_eq!(batch[i].1.z.to_bits(), wt.z.to_bits());
                let (fp, ft) = super::nurbs_curve_point_and_tangent_fast(
                    &eval,
                    curve,
                    t,
                    Placement::identity(),
                )
                .unwrap()
                .expect("fast");
                assert!(rel_err(wp.x, fp.x) <= 1.0e-12);
                assert!(rel_err(wp.y, fp.y) <= 1.0e-12);
                assert!(rel_err(wp.z, fp.z) <= 1.0e-12);
                assert!(rel_err(wt.x, ft.x) <= 1.0e-12);
                assert!(rel_err(wt.y, ft.y) <= 1.0e-12);
                assert!(rel_err(wt.z, ft.z) <= 1.0e-12);
            }
        }
    }
    #[test]
    fn degree_four_five_fixed_and_patched_match_generic_bit_exact_with_work_parity() {
        use super::{
            basis_order, basis_sized_impl, contract_surface_partials, contract_surface_point,
            nurbs_surface_fast_in_domain_with_hint, nurbs_surface_partials_fast_in_domain_patched,
            span, Isoline, PartialsContraction, PointContraction, SurfaceEvalPoint,
            MAX_COLUMN_DEGREE,
        };
        use crate::budget::PassAllowance;
        use crate::test_support::builders::{service_context, Builder};
        use cadmpeg_ir::geometry::nurbs::{
            NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
        };
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::scalar::NonZeroReal;
        use cadmpeg_ir::topology::BodyKind;
        use cadmpeg_ir::transform::Transform;

        let make_knots = |deg: usize, spans: usize| -> Vec<f64> {
            let mut knots = vec![0.25_f64; deg + 1];
            for k in 1..spans {
                // Non-power-of-two span widths to exercise general Cox-de Boor.
                knots.push(0.25 + 0.37 * f64::from(u32::try_from(k).unwrap()));
            }
            let end = 0.25 + 0.37 * f64::from(u32::try_from(spans).unwrap());
            knots.extend(std::iter::repeat_n(end, deg + 1));
            knots
        };

        // Direct basis_order::<5, 4> and <6, 5> bit-exact parity against basis_sized::<16>.
        for (deg, knots) in [(4_usize, make_knots(4, 2)), (5_usize, make_knots(5, 2))] {
            let count = deg + 2;
            for frac in [0.0, 0.23, 0.5, 0.77, 1.0] {
                let lo = knots[deg];
                let hi = knots[count];
                let t = lo + (hi - lo) * frac;
                let s = span(&knots, deg, count, t).unwrap();
                let mut v_fix = [0.0; 6];
                let mut d_fix = [0.0; 6];
                let mut v_gen = [0.0; MAX_COLUMN_DEGREE + 1];
                let mut d_gen = [0.0; MAX_COLUMN_DEGREE + 1];
                let ok_fix = if deg == 4 {
                    basis_order::<5, 4>(&knots, s, t, &mut v_fix, &mut d_fix)
                } else {
                    basis_order::<6, 5>(&knots, s, t, &mut v_fix, &mut d_fix)
                };
                let ok_gen = basis_sized_impl::<{ MAX_COLUMN_DEGREE + 1 }, true>(
                    &knots, deg, s, t, &mut v_gen, &mut d_gen,
                );
                assert!(ok_fix && ok_gen);
                for i in 0..=deg {
                    assert_eq!(v_fix[i].to_bits(), v_gen[i].to_bits());
                    assert_eq!(d_fix[i].to_bits(), d_gen[i].to_bits());
                }
            }
        }

        let ctx = service_context();
        let builder = Builder::new();
        let ir = builder.finish(BodyKind::Sheet);
        let owners = crate::owners::Owners::new(&ir);
        let pass = PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let placed = Placement::of(
            Transform::affine([
                [0.6, -0.8, 0.0, 1.25],
                [0.8, 0.6, 0.0, -0.75],
                [0.0, 0.0, 1.0, 2.5],
            ])
            .unwrap(),
        )
        .unwrap();

        let pairs = [
            (1, 1),
            (1, 2),
            (2, 1),
            (3, 3),
            (4, 3),
            (3, 4),
            (4, 4),
            (4, 2),
            (2, 4),
            (4, 1),
            (1, 4),
            (5, 3),
            (3, 5),
            (5, 4),
            (4, 5),
            (5, 5),
        ];

        // Non-dyadic single-span Bézier bit-exact parity (`eval_basis_fixed` vs `basis_order`).
        let non_dyadic_cubic = [0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 0.3, 0.3];
        let mut vf = [0.0; 4];
        let mut df = [0.0; 4];
        let mut vg = [0.0; 4];
        let mut dg = [0.0; 4];
        assert!(super::eval_basis_fixed::<4, 3>(
            &non_dyadic_cubic,
            3,
            0.1,
            &mut vf,
            &mut df
        ));
        assert!(basis_order::<4, 3>(
            &non_dyadic_cubic,
            3,
            0.1,
            &mut vg,
            &mut dg
        ));
        for i in 0..4 {
            assert_eq!(vf[i].to_bits(), vg[i].to_bits());
            assert_eq!(df[i].to_bits(), dg[i].to_bits());
        }

        for spans in [1_usize, 2] {
            for (pu, pv) in pairs {
                let u_knots = make_knots(pu, spans);
                let v_knots = make_knots(pv, spans);
                let u_count = pu + spans;
                let v_count = pv + spans;
                let u_dom = [u_knots[pu], u_knots[u_count]];
                let v_dom = [v_knots[pv], v_knots[v_count]];
                for rational in [false, true] {
                    let grid = if rational {
                        let rows = (0..u_count)
                            .map(|i| {
                                (0..v_count)
                                    .map(|j| {
                                        let fi = f64::from(u32::try_from(i).unwrap());
                                        let fj = f64::from(u32::try_from(j).unwrap());
                                        let pt = FinitePoint3::new(Point3::new(
                                            fi * 1.2 + fj * 0.3,
                                            -fi * 0.4 + fj * 1.1,
                                            0.15 * fi * fi + 0.1 * fj * fj - 0.08 * fi * fj,
                                        ))
                                        .unwrap();
                                        let w = NonZeroReal::new(
                                            1.0 + 0.2
                                                * f64::from(u32::try_from((i + j) % 4).unwrap()),
                                        )
                                        .unwrap();
                                        WeightedPole3 {
                                            point: pt,
                                            weight: w,
                                        }
                                    })
                                    .collect()
                            })
                            .collect();
                        NurbsPoleGrid::Rational { rows }
                    } else {
                        let rows = (0..u_count)
                            .map(|i| {
                                (0..v_count)
                                    .map(|j| {
                                        let fi = f64::from(u32::try_from(i).unwrap());
                                        let fj = f64::from(u32::try_from(j).unwrap());
                                        FinitePoint3::new(Point3::new(
                                            fi * 1.2 + fj * 0.3,
                                            -fi * 0.4 + fj * 1.1,
                                            0.15 * fi * fi + 0.1 * fj * fj - 0.08 * fi * fj,
                                        ))
                                        .unwrap()
                                    })
                                    .collect()
                            })
                            .collect();
                        NurbsPoleGrid::Polynomial { rows }
                    };
                    let surface = NurbsSurface::new(
                        NurbsSurfaceAxis::new(u32::try_from(pu).unwrap(), u_knots.clone(), false),
                        NurbsSurfaceAxis::new(u32::try_from(pv).unwrap(), v_knots.clone(), false),
                        grid,
                        false,
                    )
                    .unwrap();

                    for placement in [Placement::identity(), placed] {
                        let mut patch = None;
                        let mut hint_fast = None;
                        let mut hint_patch = None;
                        for (fu, fv) in [(0.21, 0.31), (0.39, 0.44), (0.71, 0.83)] {
                            let u = u_dom[0] + (u_dom[1] - u_dom[0]) * fu;
                            let v = v_dom[0] + (v_dom[1] - v_dom[0]) * fv;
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
                                placement: &placement,
                            };

                            let before_gen = slice.slice().consumed();
                            let gen = contract_surface_partials::<{ MAX_COLUMN_DEGREE + 1 }>(
                                &eval, &surface, &at,
                            )
                            .unwrap()
                            .unwrap();
                            let gen_work = slice.slice().consumed() - before_gen;

                            let before_fix = slice.slice().consumed();
                            let fix =
                                nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                                    &eval,
                                    &surface,
                                    [u, v],
                                    [u_dom, v_dom],
                                    &placement,
                                    &mut hint_fast,
                                )
                                .unwrap()
                                .unwrap();
                            let fix_work = slice.slice().consumed() - before_fix;

                            let before_patched = slice.slice().consumed();
                            let patched = nurbs_surface_partials_fast_in_domain_patched(
                                &eval,
                                &surface,
                                [u, v],
                                [u_dom, v_dom],
                                &placement,
                                &mut hint_patch,
                                &mut patch,
                            )
                            .unwrap()
                            .unwrap();
                            let patched_work = slice.slice().consumed() - before_patched;

                            assert_eq!(
                                fix_work, gen_work,
                                "work parity ({pu},{pv}) rat={rational}"
                            );
                            assert_eq!(
                                patched_work, gen_work,
                                "patched work parity ({pu},{pv}) rat={rational}"
                            );
                            for (label, got, exact) in
                                [("fixed", fix, true), ("patched", patched, false)]
                            {
                                for (axis, actual, expected) in [
                                    ("px", got.point.x, gen.point.x),
                                    ("py", got.point.y, gen.point.y),
                                    ("pz", got.point.z, gen.point.z),
                                    ("dux", got.du.x, gen.du.x),
                                    ("duy", got.du.y, gen.du.y),
                                    ("duz", got.du.z, gen.du.z),
                                    ("dvx", got.dv.x, gen.dv.x),
                                    ("dvy", got.dv.y, gen.dv.y),
                                    ("dvz", got.dv.z, gen.dv.z),
                                ] {
                                    if exact {
                                        assert_eq!(
                                            actual.to_bits(),
                                            expected.to_bits(),
                                            "{label} {axis} ({pu},{pv})"
                                        );
                                    } else {
                                        assert!(
                                            (actual - expected).abs()
                                                <= 1.0e-12 * (1.0 + expected.abs()),
                                            "{label} {axis} ({pu},{pv}): {actual} vs {expected}"
                                        );
                                    }
                                }
                            }

                            // Point-only fixed vs generic parity & WorkBudget parity.
                            let before_pt_gen = slice.slice().consumed();
                            let pt_gen = contract_surface_point::<{ MAX_COLUMN_DEGREE + 1 }>(
                                &eval, &surface, &at,
                            )
                            .unwrap()
                            .unwrap();
                            let pt_gen_work = slice.slice().consumed() - before_pt_gen;
                            let mut pt_hint = None;
                            let before_pt_fix = slice.slice().consumed();
                            let pt_fix =
                                nurbs_surface_fast_in_domain_with_hint::<PointContraction>(
                                    &eval,
                                    &surface,
                                    [u, v],
                                    [u_dom, v_dom],
                                    &placement,
                                    &mut pt_hint,
                                )
                                .unwrap()
                                .unwrap();
                            let pt_fix_work = slice.slice().consumed() - before_pt_fix;
                            assert_eq!(pt_fix_work, pt_gen_work);
                            assert_eq!(pt_fix.x.to_bits(), pt_gen.x.to_bits());
                            assert_eq!(pt_fix.y.to_bits(), pt_gen.y.to_bits());
                            assert_eq!(pt_fix.z.to_bits(), pt_gen.z.to_bits());
                        }

                        // Degree-4 Isoline::new & Isoline::across parity.
                        if pu == 4 || pv == 4 {
                            let u = u_dom[0] + (u_dom[1] - u_dom[0]) * 0.37;
                            let v = v_dom[0] + (v_dom[1] - v_dom[0]) * 0.61;
                            let want =
                                nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                                    &eval,
                                    &surface,
                                    [u, v],
                                    [u_dom, v_dom],
                                    &placement,
                                    &mut None,
                                )
                                .unwrap()
                                .unwrap();
                            let iso_u = Isoline::new(
                                &eval,
                                &surface,
                                u,
                                [u_dom, v_dom],
                                &placement,
                                None,
                                super::IsolineSlice {
                                    span_bases: None,
                                    range: None,
                                },
                            )
                            .unwrap()
                            .unwrap();
                            let got_u = iso_u.partials::<true>(&eval, v).unwrap().unwrap();
                            assert!(got_u.point.distance(want.point) <= 1.0e-12);
                            assert!((got_u.du - want.du).norm() <= 1.0e-12);
                            assert!((got_u.dv - want.dv).norm() <= 1.0e-12);
                            let iso_v = Isoline::across(
                                &eval,
                                &surface,
                                v,
                                [u_dom, v_dom],
                                &placement,
                                None,
                                None,
                            )
                            .unwrap()
                            .unwrap();
                            let got_v = iso_v.partials::<true>(&eval, u).unwrap().unwrap();
                            assert!(got_v.point.distance(want.point) <= 1.0e-12);
                            assert!((got_v.du - want.du).norm() <= 1.0e-12);
                            assert!((got_v.dv - want.dv).norm() <= 1.0e-12);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn eval_basis_fixed_degree4_dyadic_and_general_matches_basis_order_bit_exact() {
        use super::{basis_order, basis_sized_impl, eval_basis_fixed};

        // Dyadic power-of-two single-span degree-4 Bézier intervals.
        for &(low, width) in &[
            (0.0, 1.0),
            (-2.0, 0.5),
            (3.25, 2.0),
            (1.0, 0.125),
            (-16.0, 16.0),
            (0.0, 3.0), // non-dyadic width must fall back bit-exact
        ] {
            let high = low + width;
            let knots = [low, low, low, low, low, high, high, high, high, high];
            for step in 0..=32 {
                let t = low + width * (f64::from(step) / 32.0);
                let mut vf = [0.0; 5];
                let mut df = [0.0; 5];
                let mut vb = [0.0; 5];
                let mut db = [0.0; 5];
                let mut vs = [0.0; 5];
                let mut ds = [0.0; 5];
                assert!(eval_basis_fixed::<5, 4>(&knots, 4, t, &mut vf, &mut df));
                assert!(basis_order::<5, 4>(&knots, 4, t, &mut vb, &mut db));
                assert!(basis_sized_impl::<5, true>(
                    &knots, 4, 4, t, &mut vs, &mut ds
                ));
                for lane in 0..5 {
                    assert_eq!(
                        vf[lane].to_bits(),
                        vb[lane].to_bits(),
                        "deg4 value mismatch width={width} step={step} lane={lane}"
                    );
                    assert_eq!(
                        df[lane].to_bits(),
                        db[lane].to_bits(),
                        "deg4 slope mismatch width={width} step={step} lane={lane}"
                    );
                    assert_eq!(vf[lane].to_bits(), vs[lane].to_bits());
                    assert_eq!(df[lane].to_bits(), ds[lane].to_bits());
                }
            }
        }
        // Signed-zero right endpoint must match basis_order bit-for-bit.
        let neg_zero_knots = [-1.0, -1.0, -1.0, -1.0, -1.0, -0.0, -0.0, -0.0, -0.0, -0.0];
        let (mut vf, mut df, mut vb, mut db) = ([0.0; 5], [0.0; 5], [0.0; 5], [0.0; 5]);
        assert!(eval_basis_fixed::<5, 4>(
            &neg_zero_knots,
            4,
            0.0,
            &mut vf,
            &mut df
        ));
        assert!(basis_order::<5, 4>(
            &neg_zero_knots,
            4,
            0.0,
            &mut vb,
            &mut db
        ));
        for lane in 0..5 {
            assert_eq!(vf[lane].to_bits(), vb[lane].to_bits());
            assert_eq!(df[lane].to_bits(), db[lane].to_bits());
        }
        // Non-uniform multi-span degree-4 knot vector.
        let knots = [0.0, 0.0, 0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0, 1.0, 1.0];
        for (span_idx, lo, hi) in [(4, 0.0, 0.3), (5, 0.3, 0.7), (6, 0.7, 1.0)] {
            for step in 0..=16 {
                let t = lo + (hi - lo) * (f64::from(step) / 16.0);
                let mut vf = [0.0; 5];
                let mut df = [0.0; 5];
                let mut vs = [0.0; 5];
                let mut ds = [0.0; 5];
                assert!(eval_basis_fixed::<5, 4>(
                    &knots, span_idx, t, &mut vf, &mut df
                ));
                assert!(basis_sized_impl::<5, true>(
                    &knots, 4, span_idx, t, &mut vs, &mut ds
                ));
                for lane in 0..5 {
                    assert_eq!(vf[lane].to_bits(), vs[lane].to_bits());
                    assert_eq!(df[lane].to_bits(), ds[lane].to_bits());
                }
            }
        }
    }

    #[test]
    fn patched_partials_matches_unpatched_bit_exact_across_span_transitions() {
        use super::{
            nurbs_surface_fast_in_domain_with_hint, nurbs_surface_partials_fast_in_domain_patched,
            LocalSurfacePatch, PartialsContraction,
        };
        use cadmpeg_ir::geometry::nurbs::{
            NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
        };
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::scalar::NonZeroReal;

        let ir = crate::test_support::builders::Builder::new()
            .finish(cadmpeg_ir::topology::BodyKind::Sheet);
        let ctx = crate::test_support::builders::service_context();
        let owners = crate::owners::Owners::new(&ir);
        let pass = crate::budget::PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = crate::context::Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let placement = Placement::identity();
        let u_knots = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0];
        let v_knots = vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0];
        let mut rat_rows = Vec::new();
        for i in 0_u32..6 {
            let mut row = Vec::new();
            for j in 0_u32..5 {
                let u = f64::from(i) / 5.0;
                let v = f64::from(j) / 4.0;
                let w = 0.8 + 0.15 * f64::from((i + 2 * j) % 3);
                row.push(WeightedPole3 {
                    point: FinitePoint3::new(Point3::new(
                        u * 2.0,
                        v * 3.0,
                        (u * v).sin() + 0.1 * u * u,
                    ))
                    .unwrap(),
                    weight: NonZeroReal::new(w).unwrap(),
                });
            }
            rat_rows.push(row);
        }
        let rat_surf = NurbsSurface::new(
            NurbsSurfaceAxis::new(4, u_knots, false),
            NurbsSurfaceAxis::new(3, v_knots, false),
            NurbsPoleGrid::Rational { rows: rat_rows },
            false,
        )
        .unwrap();
        let domain = [[0.0, 1.0], [0.0, 1.0]];
        let mut hint_p = None;
        let mut hint_u = None;
        let mut patch: Option<Box<LocalSurfacePatch<'_>>> = None;
        for &(u, v) in &[
            (0.1, 0.1),
            (0.25, 0.3),
            (0.6, 0.2),
            (0.75, 0.8),
            (0.2, 0.7),
            (0.95, 0.95),
        ] {
            let before_p = eval.work.slice().consumed();
            let got = nurbs_surface_partials_fast_in_domain_patched(
                &eval,
                &rat_surf,
                [u, v],
                domain,
                &placement,
                &mut hint_p,
                &mut patch,
            )
            .unwrap()
            .unwrap();
            let used_p = eval.work.slice().consumed() - before_p;

            let before_u = eval.work.slice().consumed();
            let want = nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                &eval,
                &rat_surf,
                [u, v],
                domain,
                &placement,
                &mut hint_u,
            )
            .unwrap()
            .unwrap();
            let used_u = eval.work.slice().consumed() - before_u;

            assert_eq!(used_p, used_u, "work debit mismatch at ({u}, {v})");
            assert_eq!(got.point.x.to_bits(), want.point.x.to_bits());
            assert_eq!(got.point.y.to_bits(), want.point.y.to_bits());
            assert_eq!(got.point.z.to_bits(), want.point.z.to_bits());
            assert_eq!(got.du.x.to_bits(), want.du.x.to_bits());
            assert_eq!(got.du.y.to_bits(), want.du.y.to_bits());
            assert_eq!(got.du.z.to_bits(), want.du.z.to_bits());
            assert_eq!(got.dv.x.to_bits(), want.dv.x.to_bits());
            assert_eq!(got.dv.y.to_bits(), want.dv.y.to_bits());
            assert_eq!(got.dv.z.to_bits(), want.dv.z.to_bits());
        }
    }
    #[test]
    fn linear_curve_span_rejects_nan_bad_endpoints_and_extreme_knots() {
        use cadmpeg_ir::geometry::nurbs::NurbsCurve;
        use cadmpeg_ir::math::Point3;

        let ir = crate::test_support::builders::Builder::new()
            .finish(cadmpeg_ir::topology::BodyKind::Sheet);
        let ctx = crate::test_support::builders::service_context();
        let owners = crate::owners::Owners::new(&ir);
        let pass = crate::budget::PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = crate::context::Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let placement = Placement::identity();

        let unit = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        let cache = CurveSpanCache::for_nurbs(&unit);
        assert!(matches!(cache, CurveSpanCache::Linear(_)));

        let mut local = None;
        for bad_xs in [
            [f64::NAN, 0.5, 0.75],
            [0.25, f64::NAN, 0.75],
            [0.25, 0.5, f64::NAN],
            [0.25, 1.5, 0.75],
            [0.25, -0.1, 0.75],
            [0.25, 0.5, 1.0],
        ] {
            let before = eval.work.slice().consumed();
            assert!(
                nurbs_curve_points_and_tangents_batch_cached(
                    &eval, &unit, &bad_xs, placement, &cache, &mut local
                )
                .unwrap()
                .is_none(),
                "points_and_tangents must reject {bad_xs:?}"
            );
            assert!(
                nurbs_curve_speeds_batch_cached(&eval, &unit, &bad_xs, placement, &cache)
                    .unwrap()
                    .is_none(),
                "speeds must reject {bad_xs:?}"
            );
            assert_eq!(eval.work.slice().consumed(), before);
        }

        let extreme = NurbsCurve::from_lanes(
            1,
            vec![0.0, 0.0, 1.0e250, 1.0e250],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0e-100, 0.0, 0.0)],
            None,
            false,
        )
        .unwrap();
        assert!(LinearCurveSpan::try_from_single_linear(&extreme).is_none());
        let extreme_cache = CurveSpanCache::for_nurbs(&extreme);
        assert!(matches!(extreme_cache, CurveSpanCache::Single(_)));
        assert!(nurbs_curve_speeds_batch_cached(
            &eval,
            &extreme,
            &[0.0, 0.25e250, 0.5e250],
            placement,
            &extreme_cache
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn local_surface_patch_span_hit_matches_cold_path_with_budget_charge_and_dyadic_guard() {
        use super::{
            nurbs_surface_fast_in_domain_with_hint, nurbs_surface_partials_fast_in_domain_patched,
            LocalSurfacePatch, PartialsContraction,
        };
        use cadmpeg_ir::geometry::nurbs::{
            NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
        };
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FinitePoint3;
        use cadmpeg_ir::scalar::NonZeroReal;

        let ir = crate::test_support::builders::Builder::new()
            .finish(cadmpeg_ir::topology::BodyKind::Sheet);
        let ctx = crate::test_support::builders::service_context();
        let owners = crate::owners::Owners::new(&ir);
        let pass = crate::budget::PassAllowance::new(1 << 24);
        let slice = pass.face_slice();
        let eval = crate::context::Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice,
        };
        let placement = Placement::identity();

        let make_rat_bezier = |u_high: f64, v_high: f64, z_shift: f64| {
            let u_knots = vec![
                0.0, 0.0, 0.0, 0.0, 0.0, u_high, u_high, u_high, u_high, u_high,
            ];
            let v_knots = vec![0.0, 0.0, 0.0, 0.0, v_high, v_high, v_high, v_high];
            let mut rows = Vec::new();
            for i in 0_u32..5 {
                let mut row = Vec::new();
                for j in 0_u32..4 {
                    let u = f64::from(i) / 4.0;
                    let v = f64::from(j) / 3.0;
                    row.push(WeightedPole3 {
                        point: FinitePoint3::new(Point3::new(
                            u * 2.0,
                            v * 3.0,
                            z_shift + 0.25 * u * v + 0.1 * u * u,
                        ))
                        .unwrap(),
                        weight: NonZeroReal::new(0.85 + 0.1 * f64::from((i + j) % 3)).unwrap(),
                    });
                }
                rows.push(row);
            }
            NurbsSurface::new(
                NurbsSurfaceAxis::new(4, u_knots, false),
                NurbsSurfaceAxis::new(3, v_knots, false),
                NurbsPoleGrid::Rational { rows },
                false,
            )
            .unwrap()
        };

        // Dyadic power-of-two Bezier ([0, 1] x [0, 0.5]) -> both axes populate DyadicBezier.
        let dyadic = make_rat_bezier(1.0, 0.5, 0.0);
        // Non-dyadic Bezier ([0, 3] x [0, 0.3]) -> power-of-two width guard rejects DyadicBezier, falls back to basis_order_cold.
        let non_dyadic = make_rat_bezier(3.0, 0.3, 1.5);
        // Second dyadic surface with identical degrees/spans/knots shape to test pointer-identity separation.
        let other_dyadic = make_rat_bezier(1.0, 0.5, 7.0);

        let mut patch: Option<Box<LocalSurfacePatch<'_>>> = None;
        let mut hint_p = None;
        let mut hint_u = None;

        for (surf, dom, expect_bezier, pts) in [
            (
                &dyadic,
                [[0.0, 1.0], [0.0, 0.5]],
                true,
                &[(0.125, 0.1), (0.375, 0.25), (0.75, 0.4), (1.0, 0.5)][..],
            ),
            (
                &other_dyadic,
                [[0.0, 1.0], [0.0, 0.5]],
                true,
                &[(0.125, 0.1), (0.5, 0.25)][..],
            ),
            (
                &non_dyadic,
                [[0.0, 3.0], [0.0, 0.3]],
                false,
                &[(0.4, 0.05), (1.7, 0.18), (3.0, 0.3)][..],
            ),
        ] {
            for &(u, v) in pts {
                let before_p = eval.work.slice().consumed();
                let got = nurbs_surface_partials_fast_in_domain_patched(
                    &eval,
                    surf,
                    [u, v],
                    dom,
                    &placement,
                    &mut hint_p,
                    &mut patch,
                )
                .unwrap()
                .unwrap();
                let used_p = eval.work.slice().consumed() - before_p;

                let p = patch.as_ref().unwrap();
                assert_eq!(p.u_bezier.is_some(), expect_bezier);
                assert_eq!(p.v_bezier.is_some(), expect_bezier);

                let before_u = eval.work.slice().consumed();
                let want = nurbs_surface_fast_in_domain_with_hint::<PartialsContraction>(
                    &eval,
                    surf,
                    [u, v],
                    dom,
                    &placement,
                    &mut hint_u,
                )
                .unwrap()
                .unwrap();
                let used_u = eval.work.slice().consumed() - before_u;

                assert_eq!(used_p, used_u, "work budget charge mismatch at ({u}, {v})");
                for (actual, expected) in [
                    (got.point.x, want.point.x),
                    (got.point.y, want.point.y),
                    (got.point.z, want.point.z),
                    (got.du.x, want.du.x),
                    (got.du.y, want.du.y),
                    (got.du.z, want.du.z),
                    (got.dv.x, want.dv.x),
                    (got.dv.y, want.dv.y),
                    (got.dv.z, want.dv.z),
                ] {
                    if expect_bezier {
                        assert_eq!(actual.to_bits(), expected.to_bits());
                    } else {
                        assert!(
                            (actual - expected).abs() <= 1.0e-12 * (1.0 + expected.abs()),
                            "non-dyadic reciprocal rounding at ({u}, {v}): {actual} vs {expected}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_canceled_weight_is_refused_and_the_exact_value_taken() {
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::topology::BodyKind;

        use crate::budget::PassAllowance;
        use crate::canonical::surface::{Chart, NurbsChart};
        use crate::context::Eval;
        use crate::test_support::builders::{service_context, Builder};
        use crate::WorkProfile;

        let knots = |degree: u32| {
            [0.0, 1.0]
                .into_iter()
                .flat_map(|end| std::iter::repeat_n(end, usize::try_from(degree).unwrap() + 1))
                .collect::<Vec<_>>()
        };
        let left = 2.0_f64.powi(-20);
        for (curved, along_u) in [(2_u32, false), (2, true), (4, false), (4, true)] {
            // The weights alternate in sign, so their sum half way is `left / 2`.
            let row = |z: f64| {
                (0..=curved)
                    .map(|i| {
                        let weight = if i % 2 == 0 { 1.0 } else { left - 1.0 };
                        ([f64::from(i), f64::from(i * i), z], weight)
                    })
                    .collect::<Vec<_>>()
            };
            let mut builder = Builder::new();
            let across = [row(0.0), row(1.0)];
            let id = if along_u {
                let columns = (0..=usize::try_from(curved).unwrap())
                    .map(|i| vec![across[0][i], across[1][i]])
                    .collect::<Vec<_>>();
                builder.nurbs((curved, knots(curved)), (1, knots(1)), &columns)
            } else {
                builder.nurbs((1, knots(1)), (curved, knots(curved)), &across)
            };
            let ir = builder.finish(BodyKind::Sheet);
            let ctx = service_context();
            let owners = crate::owners::Owners::new(&ir);
            let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &ir
                .geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == id)
                .unwrap()
                .geometry
            else {
                panic!("nurbs");
            };
            let placement = Placement::identity();
            let chart = Chart::Nurbs(NurbsChart::new(surface, placement).expect("chart"));
            for column in [
                super::Column::new(&eval, &chart, 0.5).expect("column"),
                super::Column::across(&eval, &chart, 0.5).expect("column"),
            ] {
                let isoline = column.isoline().expect("isoline");
                assert!(isoline.partials::<true>(&eval, 0.5).unwrap().is_none());
                let got = column.partials(&eval, 0.5).expect("exact value");
                let exact = chart.partials(&eval, 0.5, 0.5).expect("exact value");
                for (got, exact) in [
                    (got.point.x, exact.point.x),
                    (got.point.y, exact.point.y),
                    (got.du.x, exact.du.x),
                    (got.dv.x, exact.dv.x),
                ] {
                    assert_eq!(got.to_bits(), exact.to_bits());
                }
            }
        }
    }
}

#[cfg(test)]
mod second_partials_tests;

#[cfg(test)]
mod span_cache_and_basis_tests {
    use super::{basis, basis_order, CurveSpanCache, CURVE_SPAN_CACHE_LIMIT};
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;

    #[test]
    fn basis_degree_2_and_3_match_generic_basis_order_bit_exact() {
        let knots2 = [0.0, 0.0, 0.0, 0.3, 0.7, 1.0, 1.0, 1.0];
        for (span, ts) in [
            (2, [0.0, 0.1, 0.29]),
            (3, [0.3, 0.5, 0.69]),
            (4, [0.7, 0.85, 1.0]),
        ] {
            for t in ts {
                let (mut v1, mut s1) = ([0.0; 3], [0.0; 3]);
                let (mut v2, mut s2) = ([0.0; 3], [0.0; 3]);
                assert_eq!(
                    basis(&knots2, 2, span, t, &mut v1, &mut s1),
                    basis_order::<3, 2>(&knots2, span, t, &mut v2, &mut s2)
                );
                assert_eq!(v1.map(f64::to_bits), v2.map(f64::to_bits));
                assert_eq!(s1.map(f64::to_bits), s2.map(f64::to_bits));
            }
        }
        let knots3 = [0.0, 0.0, 0.0, 0.0, 0.25, 0.6, 1.0, 1.0, 1.0, 1.0];
        for (span, ts) in [
            (3, [0.0, 0.1, 0.24]),
            (4, [0.25, 0.4, 0.59]),
            (5, [0.6, 0.8, 1.0]),
        ] {
            for t in ts {
                let (mut v1, mut s1) = ([0.0; 4], [0.0; 4]);
                let (mut v2, mut s2) = ([0.0; 4], [0.0; 4]);
                assert_eq!(
                    basis(&knots3, 3, span, t, &mut v1, &mut s1),
                    basis_order::<4, 3>(&knots3, span, t, &mut v2, &mut s2)
                );
                assert_eq!(v1.map(f64::to_bits), v2.map(f64::to_bits));
                assert_eq!(s1.map(f64::to_bits), s2.map(f64::to_bits));
            }
        }
    }

    #[test]
    fn curve_span_cache_limit_512_and_unindexed_direct_cache_work() {
        assert_eq!(CURVE_SPAN_CACHE_LIMIT, 512);
        let make_curve = |spans: usize| {
            let n = spans + 3;
            let points: Vec<FinitePoint3> = (0..n)
                .map(|i| {
                    let x = f64::from(u32::try_from(i).unwrap());
                    FinitePoint3::new(Point3::new(x, (x * 0.1).sin(), 0.0)).unwrap()
                })
                .collect();
            let mut knots = vec![0.0; 4];
            for i in 1..spans {
                knots.push(
                    f64::from(u32::try_from(i).unwrap()) / f64::from(u32::try_from(spans).unwrap()),
                );
            }
            knots.extend([1.0; 4]);
            NurbsCurve::new(3, knots, NurbsPoles3::Polynomial { points }, false).unwrap()
        };
        let table_curve = make_curve(128);
        assert!(matches!(
            CurveSpanCache::for_nurbs(&table_curve),
            CurveSpanCache::Table { .. }
        ));
        let big_curve = make_curve(520);
        let cache = CurveSpanCache::for_nurbs(&big_curve);
        assert!(matches!(cache, CurveSpanCache::Unindexed { .. }));
        let mut local = None;
        let first = cache.with_span(&big_curve, 3, 10, &mut local, |p| p.header.span);
        assert_eq!(first, Some(10));
        let mut fresh_local = None;
        let second = cache.with_span(&big_curve, 3, 10, &mut fresh_local, |p| p.header.span);
        assert_eq!(second, Some(10));
        assert!(fresh_local.is_none());
        let third = cache.with_span(&big_curve, 3, 74, &mut fresh_local, |p| p.header.span);
        assert_eq!(third, Some(74));
        assert_eq!(fresh_local.as_ref().map(|p| p.header.span), Some(74));
        let cloned = cache.clone();
        assert!(matches!(cloned, CurveSpanCache::Unindexed { .. }));
    }
}
