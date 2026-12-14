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
use super::surface::{Chart, Partials};
use crate::context::Eval;
use crate::failure::Measure;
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
    pub(crate) fn new(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, u: f64) -> Measure<Self> {
        let isoline = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() || nurbs.column_offset.is_some() => {
                Isoline::new(
                    eval,
                    nurbs.surface,
                    u,
                    nurbs.domain,
                    nurbs.placement,
                    nurbs.column_offset,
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
    pub(crate) fn across(eval: &Eval<'_, '_>, chart: &'a Chart<'ir>, v: f64) -> Measure<Self> {
        let isoline = match chart {
            Chart::Nurbs(nurbs) if nurbs.evaluation.is_none() && nurbs.column_offset.is_none() => {
                Isoline::across(eval, nurbs.surface, v, nurbs.domain, nurbs.placement)?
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

    /// The point and first partials at `(u, s)`.
    pub(crate) fn partials(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Partials> {
        self.sample::<true>(eval, s)
    }

    /// The unnormalized surface normal at `(u, s)`.
    pub(crate) fn normal(&self, eval: &Eval<'_, '_>, s: f64) -> Measure<Vector3> {
        let partials = self.sample::<false>(eval, s)?;
        Ok(partials.du.cross(partials.dv))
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
        let knots = iso.knots.get(iso.degree..=iso.controls.len())?;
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
        eval.charge(isoline.controls.len())?;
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

impl<'a> Isoline<'a> {
    fn new(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        u: f64,
        [[u0, u1], v]: [[f64; 2]; 2],
        placement: Placement,
        offset_distance: Option<f64>,
    ) -> Measure<Option<Self>> {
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
        let mut controls = Controls::new(v_count);
        let mut across = Controls::new(v_count);
        let mut twice_across = offset_distance.map(|_| Vec::with_capacity(v_count));
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        if let Some(twice_across) = &mut twice_across {
            for j in 0..v_count {
                let mut control = [0.0; 4];
                let mut partial = [0.0; 4];
                let mut second = [0.0; 4];
                for r in 0..=u_degree {
                    let row = span + r - u_degree;
                    let Some(pole) = surface.pole(row, j) else {
                        return Ok(None);
                    };
                    let weight = if rational {
                        surface.weight(row, j).map_or(1.0, NonZeroReal::get)
                    } else {
                        1.0
                    };
                    let pole = pole.get();
                    let homogeneous = [pole.x * weight, pole.y * weight, pole.z * weight, weight];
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
        } else if rational {
            for j in 0..v_count {
                let mut control = [0.0; 4];
                let mut partial = [0.0; 4];
                for r in 0..=u_degree {
                    let row = span + r - u_degree;
                    let Some(pole) = surface.pole(row, j) else {
                        return Ok(None);
                    };
                    let weight = surface.weight(row, j).map_or(1.0, NonZeroReal::get);
                    let pole = pole.get();
                    let homogeneous = [pole.x * weight, pole.y * weight, pole.z * weight, weight];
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
        } else {
            for j in 0..v_count {
                let mut control = [0.0, 0.0, 0.0, 1.0];
                let mut partial = [0.0; 4];
                for r in 0..=u_degree {
                    let row = span + r - u_degree;
                    let Some(pole) = surface.pole(row, j) else {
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
        let kind = ControlKind::new(rational, v_degree, &controls);
        Ok(Some(Self {
            knots: surface.v_knots().as_slice(),
            degree: v_degree,
            domain: v,
            controls,
            across,
            along_u: false,
            kind,
            twice_across,
            offset_distance,
            periodic: surface.v_periodic(),
            placement,
            last_span: Cell::new(None),
            span_power: RefCell::new(None),
        }))
    }

    /// The `u`-isoline at `v` of a surface with no offset.
    fn across(
        eval: &Eval<'_, '_>,
        surface: &'a NurbsSurface,
        v: f64,
        [u, [v0, v1]]: [[f64; 2]; 2],
        placement: Placement,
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
        let mut controls = Controls::new(u_count);
        let mut across = Controls::new(u_count);
        let rational = matches!(surface.pole_grid(), NurbsPoleGrid::Rational { .. });
        if rational {
            for i in 0..u_count {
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
            for i in 0..u_count {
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
            along_u: true,
            kind,
            twice_across: None,
            offset_distance: None,
            periodic: surface.u_periodic(),
            placement,
            last_span: Cell::new(None),
            span_power: RefCell::new(None),
        }))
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
            let Some(span) = span(self.knots, self.degree, self.controls.len(), s) else {
                return Ok(None);
            };
            self.last_span.set(Some(span));
            span
        };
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
                let base = span - self.degree;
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
            let base = span - self.degree;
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
                let index = span + r - self.degree;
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
                let index = span + r - self.degree;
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
type SpanBasis = [[f64; 4]; 4];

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
            ..
        } = isoline;
        let (degree, placement) = (*degree, *placement);
        let rational = isoline.kind == ControlKind::Rational;
        let (low, high) = (*knots.get(span)?, *knots.get(span + 1)?);
        let basis = span_basis(knots, degree, span)?;
        let scale = 1.0 / (high - low);
        let base = span.checked_sub(degree)?;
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
        // Homogeneous lanes less the reference point at their weight.
        let less_reference = |lanes: [f64; 4], weight: f64| {
            [
                lanes[0] - weight * reference[0],
                lanes[1] - weight * reference[1],
                lanes[2] - weight * reference[2],
                lanes[3],
            ]
        };
        let mut point = [[0.0; 4]; 4];
        let mut partial = [[0.0; 4]; 4];
        for (r, basis) in basis.iter().enumerate().take(degree + 1) {
            let control = *controls.get(base + r)?;
            let control = less_reference(control, if rational { control[3] } else { 1.0 });
            let across = *across.get(base + r)?;
            let across = if rational {
                less_reference(across, across[3])
            } else {
                across
            };
            for power in 0..=degree {
                let coefficient = basis[power];
                for lane in 0..4 {
                    point[power][lane] += coefficient * control[lane];
                    partial[power][lane] += coefficient * across[lane];
                }
            }
        }
        let place = |lanes: &mut [f64; 4]| {
            let vector = placement.vector(Vector3::new(lanes[0], lanes[1], lanes[2]));
            lanes[..3].copy_from_slice(&[vector.x, vector.y, vector.z]);
        };
        for power in 0..=degree {
            place(&mut point[power]);
            place(&mut partial[power]);
        }
        let mut along = [[0.0; 4]; 3];
        for power in 0..degree {
            let order = f64_from_index(power + 1)? * scale;
            for lane in 0..4 {
                along[power][lane] = order * point[power + 1][lane];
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
        for i in 1..iso.controls.len() {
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
            let span = AffineSpan::of(
                iso,
                &[iso.controls[i - 1], iso.controls[i]],
                &[iso.across[i - 1], iso.across[i]],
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

/// Fast binary64 point and first partials for a plain NURBS surface of degree
/// at most [`MAX_COLUMN_DEGREE`], returning `None` to fall back to the exact
/// IR evaluator on range loss, non-normal weights, or higher degrees.
pub(crate) fn nurbs_surface_partials_fast(
    eval: &Eval<'_, '_>,
    surface: &NurbsSurface,
    u: f64,
    v: f64,
    [[u0, u1], [v0, v1]]: [[f64; 2]; 2],
    placement: Placement,
) -> Measure<Option<Partials>> {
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
    let (Some(u_span), Some(v_span)) = (
        span(u_knots, u_degree, u_count, u),
        span(v_knots, v_degree, v_count, v),
    ) else {
        return Ok(None);
    };
    let mut u_vals: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
    let mut u_slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
    let mut v_vals: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
    let mut v_slopes: Basis = [0.0; MAX_COLUMN_DEGREE + 1];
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
                let mut row_val = [0.0; 3];
                let mut row_dv = [0.0; 3];
                for (b, pole) in row[active_columns.clone()].iter().enumerate() {
                    let p = pole.get();
                    for (lane, value) in [p.x, p.y, p.z].into_iter().enumerate() {
                        row_val[lane] += v_vals[b] * value;
                        row_dv[lane] += v_slopes[b] * value;
                    }
                }
                for lane in 0..3 {
                    point[lane] += u_vals[a] * row_val[lane];
                    du_lanes[lane] += u_slopes[a] * row_val[lane];
                    dv_lanes[lane] += u_vals[a] * row_dv[lane];
                }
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
                    for (lane, value) in [p.x * w, p.y * w, p.z * w, w].into_iter().enumerate() {
                        row_val[lane] += v_vals[b] * value;
                        row_dv[lane] += v_slopes[b] * value;
                    }
                }
                for lane in 0..4 {
                    point[lane] += u_vals[a] * row_val[lane];
                    du_lanes[lane] += u_slopes[a] * row_val[lane];
                    dv_lanes[lane] += u_vals[a] * row_dv[lane];
                }
            }
        }
    }
    let (at, du, dv) = if rational {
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
    Ok(Some(Partials {
        point: placement.point(at),
        du: placement.vector(du),
        dv: placement.vector(dv),
    }))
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
    if degree == 1 {
        let left1 = t - knots[span];
        let right1 = knots[span + 1] - t;
        let denom = right1 + left1;
        let ratio = if denom == 0.0 { 0.0 } else { 1.0 / denom };
        values[0] = right1 * ratio;
        values[1] = left1 * ratio;
        slopes[0] = -ratio;
        slopes[1] = ratio;
        return values[0].is_finite()
            && values[1].is_finite()
            && slopes[0].is_finite()
            && slopes[1].is_finite();
    }
    // Give the quadratic and cubic recurrences fixed loop bounds.
    match degree {
        2 => basis_sized::<3>(knots, 2, span, t, values, slopes),
        3 => basis_sized::<4>(knots, 3, span, t, values, slopes),
        _ => basis_sized::<{ MAX_COLUMN_DEGREE + 1 }>(knots, degree, span, t, values, slopes),
    }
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
                controls,
                across,
                along_u: true,
                twice_across: None,
                offset_distance: None,
                periodic: false,
                placement,
                last_span: std::cell::Cell::new(None),
                span_power: std::cell::RefCell::new(None),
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
}
