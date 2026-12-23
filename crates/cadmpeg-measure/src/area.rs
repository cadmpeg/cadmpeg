// SPDX-License-Identifier: Apache-2.0
//! Trimmed area by Green's theorem.
//!
//! For a region `R` whose boundary runs with `R` on its left in the
//! parameter plane, `A = ∮ F(u, v) du` with `∂F/∂v = −|S_u × S_v|`, or
//! `A = ∮ G(u, v) dv` with `∂G/∂u = |S_u × S_v|` on a chart whose inner
//! integrals run along `u`. On an
//! analytic chart `F(u, v) = G(v) − G(v₀)` for an antiderivative `G` of
//! `−|N|`. Each piece integrates `F(u(t), v(t))·u'(t)` by adaptive
//! quadrature, so the listed order of a ring changes no value once its
//! traversal is known.

use crate::ahead::integrate_piece;
use crate::boundary::piece::{Piece, Sample};
use crate::boundary::ResolvedLoop;
use crate::canonical::column::{span_basis_table, Column, SpanBasis};
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::quadrature::{
    gauss_kronrod_nodes, integrate, integrate_gk7, integrate_gk7_panels, integrate_panels,
    nodes_gk7, Target, NODES, NODES_GK7,
};
use crate::reason::UnavailableReason;
use crate::region::{ClosedRegion, LoopIntegral, LoopShape, Region};
use crate::tolerance::{LOOP_DEGENERATE_RELATIVE_AREA, QUADRATURE_ACCEPTANCE_RELATIVE};

/// An area and its quadrature error estimate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Area {
    pub(crate) value: f64,
    pub(crate) numeric_error: f64,
}

fn elliptic_cone() -> MeasureFailure {
    MeasureFailure::unavailable(
        UnavailableReason::CarrierEllipticCone,
        None,
        "area on a cone with an elliptic cross-section is not computed",
    )
}

fn antiderivative(chart: &Chart, v: f64) -> Measure<f64> {
    chart.area_antiderivative(v).ok_or_else(elliptic_cone)
}

/// `∮ (G(v) − G(base)) du` over one loop on an analytic chart, or
/// `∮ F du` with the generic inner integral `F(u, v) = −∫_base^v |N(u, s)| ds`
/// on a NURBS or procedural chart. `scale` is the length the quadrature target
/// is relative to.
pub(crate) fn loop_integral(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedLoop<'_>,
    base: f64,
    scale: f64,
) -> Measure<LoopIntegral> {
    if matches!(
        chart,
        Chart::Nurbs(_) | Chart::Procedural(_) | Chart::Canal(_)
    ) || chart.elliptic()
    {
        return generic_loop_integral(eval, chart, resolved, base, scale);
    }
    cut_loop_integral(eval, chart, resolved, base, None, scale)
}

/// Loop integral for sign and non-degeneracy classification only. Uses a
/// certified coarse G3/K7 pass on generic charts and falls back to exact
/// [`loop_integral`] whenever the result is uncertain. Returns `(integral, exact)`.
pub(crate) fn loop_integral_for_classification(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedLoop<'_>,
    base: f64,
    scale: f64,
) -> Measure<(LoopIntegral, bool)> {
    if matches!(
        chart,
        Chart::Nurbs(_) | Chart::Procedural(_) | Chart::Canal(_)
    ) || chart.elliptic()
    {
        if let Some(coarse) = generic_loop_integral_coarse(eval, chart, resolved, base, scale)? {
            return Ok((coarse, false));
        }
        return Ok((
            generic_loop_integral(eval, chart, resolved, base, scale)?,
            true,
        ));
    }
    Ok((
        cut_loop_integral(eval, chart, resolved, base, None, scale)?,
        true,
    ))
}

/// A loop's cut: the period its pieces' `v` is taken modulo, from `base`,
/// and per piece the parameters where the piece crosses the cut.
#[derive(Clone, Copy)]
pub(crate) struct LoopCut<'a> {
    pub(crate) period: f64,
    pub(crate) breaks: &'a [Vec<f64>],
}

impl LoopCut<'_> {
    /// `v` taken in `[base, base + period)`.
    pub(crate) fn wrap(&self, base: f64, v: f64) -> f64 {
        base + (v - base).rem_euclid(self.period)
    }

    /// The piece's own breaks and its cut crossings.
    pub(crate) fn breaks(cut: Option<&Self>, position: usize, own: Vec<f64>) -> Vec<f64> {
        let mut breaks = own;
        if let Some(crossings) = cut.and_then(|cut| cut.breaks.get(position)) {
            breaks.extend(crossings.iter().copied());
        }
        breaks
    }
}

/// `∮ (G(v) − G(base)) du` over one loop on an analytic chart, with each
/// piece's `v` taken modulo the cut's period when the domain is cut.
fn cut_loop_integral(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedLoop<'_>,
    base: f64,
    cut: Option<LoopCut<'_>>,
    scale: f64,
) -> Measure<LoopIntegral> {
    let g0 = antiderivative(chart, base)?;
    let target = Target::outer([scale * scale; 2]).with_active([true, false]);
    let mut value = 0.0_f64;
    let mut error = 0.0_f64;
    let mut swept = 0.0_f64;
    for (position, piece) in resolved.pieces.iter().enumerate() {
        let bridge = Bridge::of(eval, chart, &resolved.pieces, position)?;
        let mut charge = |units| eval.charge(units);
        let mut integrand = |t: f64| -> Measure<[f64; 2]> {
            let sample = piece.sample(eval, chart, t)?;
            let v = cut.map_or(sample.uv[1], |cut| cut.wrap(base, sample.uv[1]));
            Ok([
                (antiderivative(chart, v)? - g0) * sample.duv[0],
                bridge.swept(eval, chart, t, sample.uv, sample.swept)?,
            ])
        };
        let integral = integrate(
            &mut charge,
            &mut integrand,
            piece.t0,
            piece.t1,
            &LoopCut::breaks(cut.as_ref(), position, piece.breaks()),
            target,
        )?;
        value += integral.value[0];
        error += integral.error[0];
        swept += integral.value[1].abs()
            + bridge.ends(0, |[_, v]| {
                let v = cut.map_or(v, |cut| cut.wrap(base, v));
                antiderivative(chart, v).map(|g| g - g0)
            })?;
    }
    accept(error, scale)?;
    Ok(LoopIntegral {
        value,
        error: error + settled(swept)?,
        base,
    })
}

/// A synthesized segment's ends, taken from the inverted ends of the pieces
/// it joins, and the remaining inversion steps of those ends. The joined
/// pieces carry the curve's own parameter velocity, so their integrals end
/// where the exact ends are, while the segment runs between the inverted
/// ends: an end off by a step `δ` moves the loop integral by the inner
/// integral there times `δ` along the integration axis, and moves the
/// segment itself across the surface.
struct Bridge {
    ends: Option<[([f64; 2], [f64; 2]); 2]>,
}

impl Bridge {
    fn of(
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

    /// The area per unit of the piece parameter that the piece sweeps at
    /// `t`: on a bridged segment, `|N|` times a bound on the parameter-plane
    /// area the step interpolated between its ends spans with the segment;
    /// elsewhere the sample's own `swept`.
    fn swept(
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

    /// `|inner(from)|·δ_from + |inner(to)|·δ_to` along `axis`, the
    /// integration axis of the loop integral.
    fn ends(&self, axis: usize, inner: impl Fn([f64; 2]) -> Measure<f64>) -> Measure<f64> {
        let Some(ends) = self.ends else {
            return Ok(0.0);
        };
        let mut moved = 0.0;
        for (uv, step) in ends {
            if step[axis] != 0.0 {
                moved += inner(uv)?.abs() * step[axis];
            }
        }
        Ok(moved)
    }
}

/// The area by which the breaks at a piece's crease crossings may stand off
/// the exact crossings. Across a knot line where a NURBS surface is only C0
/// the integrand jumps, and the break found there is off the line by its
/// own distance to it plus the remaining inversion step: over the piece
/// parameter that covers, the quadrature integrates the wrong side's
/// values, so the jump times that parameter span.
fn crease_shift(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    piece: &Piece<'_>,
    density: impl Fn(f64) -> Measure<f64>,
) -> Measure<f64> {
    let Chart::Nurbs(nurbs) = chart else {
        return Ok(0.0);
    };
    let (low, high) = (piece.t0.min(piece.t1), piece.t0.max(piece.t1));
    let mut shift = 0.0;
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
                    period
                        .map_or(offset, |period| offset - period * (offset / period).round())
                        .abs()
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
                return Ok(f64::INFINITY);
            }
            if offset == 0.0 {
                continue;
            }
            let span = (offset / sample.duv[axis].abs()).min(high - low);
            let jump = density((t + span).min(high))? - density((t - span).max(low))?;
            shift += jump.abs() * span;
        }
    }
    Ok(shift)
}

/// The area error the boundary's remaining inversion steps leave, where
/// every boundary point's step is determined.
fn settled(swept: f64) -> Measure<f64> {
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

fn accept(error: f64, scale: f64) -> Measure<()> {
    if error > QUADRATURE_ACCEPTANCE_RELATIVE * scale * scale {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::QuadratureNotConverged,
            None,
            "the area quadrature did not converge",
        ));
    }
    Ok(())
}

fn chart_span_bases(chart: &Chart<'_>, along_u: bool) -> Option<Vec<Option<SpanBasis>>> {
    let Chart::Nurbs(nurbs) = chart else {
        return None;
    };
    if nurbs.evaluation.is_some() || nurbs.column_offset.is_some() {
        return None;
    }
    if along_u {
        let degree = usize::try_from(nurbs.surface.u_degree()).ok()?;
        span_basis_table(
            nurbs.surface.u_knots().as_slice(),
            degree,
            nurbs.surface.u_count(),
        )
    } else {
        let degree = usize::try_from(nurbs.surface.v_degree()).ok()?;
        span_basis_table(
            nurbs.surface.v_knots().as_slice(),
            degree,
            nurbs.surface.v_count(),
        )
    }
}

fn eval_gk15_normals(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    a: f64,
    b: f64,
) -> Measure<[[f64; 1]; NODES]> {
    const FALLBACK_ORDER: [usize; NODES] = [7, 0, 14, 1, 13, 2, 12, 3, 11, 4, 10, 5, 9, 6, 8];
    let xs = gauss_kronrod_nodes(a, b);
    if let Some(norms) = column.sample_span_normals_norm::<NODES>(eval, &xs)? {
        return Ok(norms.map(|n| [n]));
    }
    let mut out = [[0.0; 1]; NODES];
    for idx in FALLBACK_ORDER {
        out[idx] = [column.normal(eval, xs[idx])?.norm()];
    }
    Ok(out)
}

fn eval_gk7_normals(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    a: f64,
    b: f64,
) -> Measure<[[f64; 1]; NODES_GK7]> {
    const FALLBACK_ORDER: [usize; NODES_GK7] = [3, 0, 6, 1, 5, 2, 4];
    let xs = nodes_gk7(a, b);
    if let Some(norms) = column.sample_span_normals_norm::<NODES_GK7>(eval, &xs)? {
        return Ok(norms.map(|n| [n]));
    }
    let mut out = [[0.0; 1]; NODES_GK7];
    for idx in FALLBACK_ORDER {
        out[idx] = [column.normal(eval, xs[idx])?.norm()];
    }
    Ok(out)
}

/// `∫_from^to |N(u, s)| ds` along a `v`-isoline and its error estimate.
fn inner(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    u: f64,
    [from, to]: [f64; 2],
    scale: f64,
    span_bases: Option<&[Option<SpanBasis>]>,
) -> Measure<(f64, f64)> {
    let column = Column::new_with_bases_in_range(eval, chart, u, span_bases, Some([from, to]))?;
    if let Some((value, error)) = column.affine(eval)?.and_then(|a| a.area(from, to)) {
        return Ok((value, error));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.v_breaks(), nurbs.width(0)),
        _ => (&[][..], 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut eval_panel = |a: f64, b: f64| eval_gk15_normals(eval, &column, a, b);
    let integral = integrate_panels(
        &mut charge,
        &mut eval_panel,
        from,
        to,
        breaks,
        Target::inner([scale * scale / width]),
    )?;
    if !integral.converged {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::QuadratureNotConverged,
            None,
            "the inner area quadrature did not converge",
        ));
    }
    Ok((integral.value[0], integral.error[0]))
}

/// `∫_from^to |N(s, v)| ds` along a `u`-isoline of a NURBS chart and its
/// error estimate.
fn inner_across(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    v: f64,
    [from, to]: [f64; 2],
    scale: f64,
    span_bases: Option<&[Option<SpanBasis>]>,
) -> Measure<(f64, f64)> {
    let row = Column::across_with_bases_in_range(eval, chart, v, span_bases, Some([from, to]))?;
    if let Some((value, error)) = row.affine(eval)?.and_then(|a| a.area(from, to)) {
        return Ok((value, error));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.u_breaks(), nurbs.width(1)),
        _ => (&[][..], 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut eval_panel = |a: f64, b: f64| eval_gk15_normals(eval, &row, a, b);
    let integral = integrate_panels(
        &mut charge,
        &mut eval_panel,
        from,
        to,
        breaks,
        Target::inner([scale * scale / width]),
    )?;
    if !integral.converged {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::QuadratureNotConverged,
            None,
            "the inner area quadrature did not converge",
        ));
    }
    Ok((integral.value[0], integral.error[0]))
}

fn generic_loop_integral(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedLoop<'_>,
    base: f64,
    scale: f64,
) -> Measure<LoopIntegral> {
    let target = Target::outer([scale * scale; 3]).with_active([true, true, false]);
    let along_u = match chart {
        Chart::Nurbs(nurbs) if chart.inner_along_u() => Some(nurbs.domain[0][0]),
        _ => None,
    };
    let span_bases = chart_span_bases(chart, along_u.is_some());
    let bases = span_bases.as_deref();
    let mut value = 0.0_f64;
    let mut error = 0.0_f64;
    let mut swept = 0.0_f64;
    for (position, piece) in resolved.pieces.iter().enumerate() {
        let bridge = Bridge::of(eval, chart, &resolved.pieces, position)?;
        let node = |eval: &Eval<'_, '_>, t: f64, sample: Sample| -> Measure<[f64; 3]> {
            let swept = bridge.swept(eval, chart, t, sample.uv, sample.swept)?;
            if let Some(u0) = along_u {
                if sample.duv[1] == 0.0 {
                    return Ok([0.0, 0.0, swept]);
                }
                let (row, row_error) =
                    inner_across(eval, chart, sample.uv[1], [u0, sample.uv[0]], scale, bases)?;
                return Ok([row * sample.duv[1], row_error * sample.duv[1].abs(), swept]);
            }
            if sample.duv[0] == 0.0 {
                return Ok([0.0, 0.0, swept]);
            }
            let (column, column_error) = inner(
                eval,
                chart,
                sample.uv[0],
                [base, sample.uv[1]],
                scale,
                bases,
            )?;
            Ok([
                -column * sample.duv[0],
                column_error * sample.duv[0].abs(),
                swept,
            ])
        };
        let density = |t: f64| node(eval, t, piece.sample(eval, chart, t)?);
        let integral = integrate_piece(
            eval,
            chart,
            piece,
            &crate::flux::outer_breaks(eval, chart, piece)?,
            target,
            &node,
        )?;
        if !integral.converged {
            return Err(MeasureFailure::unavailable(
                UnavailableReason::QuadratureNotConverged,
                None,
                "the outer area quadrature did not converge",
            ));
        }
        value += integral.value[0];
        error += integral.error[0] + integral.value[1].abs();
        swept += integral.value[2].abs()
            + crease_shift(eval, chart, piece, |t| density(t).map(|[value, ..]| value))?
            + match along_u {
                Some(u0) => bridge.ends(1, |[u, v]| {
                    inner_across(eval, chart, v, [u0, u], scale, bases).map(|(row, _)| row)
                })?,
                None => bridge.ends(0, |[u, v]| {
                    inner(eval, chart, u, [base, v], scale, bases).map(|(column, _)| column)
                })?,
            };
    }
    accept(error, scale)?;
    Ok(LoopIntegral {
        value,
        error: error + settled(swept)?,
        base,
    })
}

const COARSE_OUTER_PANELS: usize = 32;
const COARSE_INNER_PANELS: usize = 32;
const COARSE_OUTER_RELATIVE: f64 = 1.0e-2;
const COARSE_INNER_RELATIVE: f64 = 1.0e-3;

fn inner_coarse(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    u: f64,
    [from, to]: [f64; 2],
    scale: f64,
    span_bases: Option<&[Option<SpanBasis>]>,
) -> Measure<Option<(f64, f64)>> {
    let column = Column::new_with_bases_in_range(eval, chart, u, span_bases, Some([from, to]))?;
    if let Some((value, error)) = column.affine(eval)?.and_then(|a| a.area(from, to)) {
        return Ok(Some((value, error)));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.v_breaks(), nurbs.width(0)),
        _ => (&[][..], 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut eval_panel = |a: f64, b: f64| eval_gk7_normals(eval, &column, a, b);
    let integral = integrate_gk7_panels(
        &mut charge,
        &mut eval_panel,
        from,
        to,
        breaks,
        Target::inner([scale * scale / width]).with_relative(COARSE_INNER_RELATIVE),
        COARSE_INNER_PANELS,
    )?;
    Ok(integral
        .converged
        .then_some((integral.value[0], integral.error[0])))
}

fn inner_across_coarse(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    v: f64,
    [from, to]: [f64; 2],
    scale: f64,
    span_bases: Option<&[Option<SpanBasis>]>,
) -> Measure<Option<(f64, f64)>> {
    let row = Column::across_with_bases_in_range(eval, chart, v, span_bases, Some([from, to]))?;
    if let Some((value, error)) = row.affine(eval)?.and_then(|a| a.area(from, to)) {
        return Ok(Some((value, error)));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.u_breaks(), nurbs.width(1)),
        _ => (&[][..], 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut eval_panel = |a: f64, b: f64| eval_gk7_normals(eval, &row, a, b);
    let integral = integrate_gk7_panels(
        &mut charge,
        &mut eval_panel,
        from,
        to,
        breaks,
        Target::inner([scale * scale / width]).with_relative(COARSE_INNER_RELATIVE),
        COARSE_INNER_PANELS,
    )?;
    Ok(integral
        .converged
        .then_some((integral.value[0], integral.error[0])))
}

fn generic_loop_integral_coarse(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    resolved: &ResolvedLoop<'_>,
    base: f64,
    scale: f64,
) -> Measure<Option<LoopIntegral>> {
    let target = Target::outer([scale * scale; 3])
        .with_relative(COARSE_OUTER_RELATIVE)
        .with_active([true, true, false]);
    let along_u = match chart {
        Chart::Nurbs(nurbs) if chart.inner_along_u() => Some(nurbs.domain[0][0]),
        _ => None,
    };
    let span_bases = chart_span_bases(chart, along_u.is_some());
    let bases = span_bases.as_deref();
    let mut value = 0.0_f64;
    let mut error = 0.0_f64;
    let mut swept = 0.0_f64;
    for (position, piece) in resolved.pieces.iter().enumerate() {
        let bridge = Bridge::of(eval, chart, &resolved.pieces, position)?;
        let uncertain = std::cell::Cell::new(false);
        let node = |t: f64, sample: Sample| -> Measure<[f64; 3]> {
            if uncertain.get() {
                return Ok([0.0; 3]);
            }
            let swept = bridge.swept(eval, chart, t, sample.uv, sample.swept)?;
            if let Some(u0) = along_u {
                if sample.duv[1] == 0.0 {
                    return Ok([0.0, 0.0, swept]);
                }
                let Some((row, row_error)) = inner_across_coarse(
                    eval,
                    chart,
                    sample.uv[1],
                    [u0, sample.uv[0]],
                    scale,
                    bases,
                )?
                else {
                    uncertain.set(true);
                    return Ok([0.0; 3]);
                };
                return Ok([row * sample.duv[1], row_error * sample.duv[1].abs(), swept]);
            }
            if sample.duv[0] == 0.0 {
                return Ok([0.0, 0.0, swept]);
            }
            let Some((column, column_error)) = inner_coarse(
                eval,
                chart,
                sample.uv[0],
                [base, sample.uv[1]],
                scale,
                bases,
            )?
            else {
                uncertain.set(true);
                return Ok([0.0; 3]);
            };
            Ok([
                -column * sample.duv[0],
                column_error * sample.duv[0].abs(),
                swept,
            ])
        };
        let breaks = crate::flux::outer_breaks(eval, chart, piece)?;
        if breaks.len() >= COARSE_OUTER_PANELS {
            return Ok(None);
        }
        let mut charge = |units| eval.charge(units);
        let mut integrand = |t: f64| node(t, piece.sample(eval, chart, t)?);
        let integral = integrate_gk7(
            &mut charge,
            &mut integrand,
            piece.t0,
            piece.t1,
            &breaks,
            target,
            COARSE_OUTER_PANELS,
        )?;
        if uncertain.get() || !integral.converged {
            return Ok(None);
        }
        let shift = crease_shift(eval, chart, piece, |t| {
            node(t, piece.sample(eval, chart, t)?).map(|[v, ..]| v)
        })?;
        if uncertain.get() {
            return Ok(None);
        }
        let ends = match along_u {
            Some(u0) => bridge.ends(1, |[u, v]| {
                let Some((row, row_err)) =
                    inner_across_coarse(eval, chart, v, [u0, u], scale, bases)?
                else {
                    uncertain.set(true);
                    return Ok(0.0);
                };
                Ok(row.abs() + row_err)
            })?,
            None => bridge.ends(0, |[u, v]| {
                let Some((col, col_err)) = inner_coarse(eval, chart, u, [base, v], scale, bases)?
                else {
                    uncertain.set(true);
                    return Ok(0.0);
                };
                Ok(col.abs() + col_err)
            })?,
        };
        if uncertain.get() {
            return Ok(None);
        }
        value += integral.value[0];
        error += integral.error[0] + integral.value[1].abs();
        swept += integral.value[2].abs() + shift + ends;
    }
    let total_error = error + swept;
    let threshold = LOOP_DEGENERATE_RELATIVE_AREA * scale * scale;
    let certified =
        value.is_finite() && total_error.is_finite() && value.abs() > 4.0 * total_error + threshold;
    Ok(certified.then_some(LoopIntegral {
        value,
        error: total_error,
        base,
    }))
}

/// The area of a chart's whole domain, `∫∫ |N| du dv`: closed forms on a
/// sphere and a torus, a quadrature on a NURBS chart.
pub(crate) fn domain_area(eval: &Eval<'_, '_>, chart: &Chart<'_>, scale: f64) -> Measure<Area> {
    if let Some(value) = chart.closed_area() {
        return Ok(Area {
            value,
            numeric_error: 0.0,
        });
    }
    let Chart::Nurbs(nurbs) = chart else {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::RegionDomainUnsupported,
            None,
            "the carrier has no finite domain",
        ));
    };
    let [[u0, u1], v] = nurbs.domain;
    let span_bases = chart_span_bases(chart, false);
    let bases = span_bases.as_deref();
    let mut charge = |units| eval.charge(units);
    let mut integrand = |u: f64| -> Measure<[f64; 2]> {
        let (column, column_error) = inner(eval, chart, u, v, scale, bases)?;
        Ok([column, column_error])
    };
    let integral = integrate(
        &mut charge,
        &mut integrand,
        u0,
        u1,
        nurbs.u_breaks(),
        Target::outer([scale * scale, scale * scale]),
    )?;
    let numeric_error = integral.error[0] + integral.value[1].abs();
    accept(numeric_error, scale)?;
    Ok(Area {
        value: integral.value[0],
        numeric_error,
    })
}

/// The area of a region: each loop oriented by its role and moved to the
/// region's common base, plus the whole domain when the region reaches the
/// domain's natural edges. A contractible loop's integral does not depend
/// on its base, so only loops with a net shift are moved.
pub(crate) fn region_area(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    region: &Region,
    shapes: &[Option<LoopShape>],
    resolved: &[Option<&ResolvedLoop<'_>>],
    scale: f64,
) -> Measure<Area> {
    if let Some(closed) = &region.closed {
        return closed_region_area(eval, chart, region, closed, resolved, scale);
    }
    let period = chart.periods()[0];
    let mut value = 0.0_f64;
    let mut numeric_error = 0.0_f64;
    for (index, member) in region.loops.iter().enumerate() {
        if member.factor == 0.0 {
            continue;
        }
        let (Some(Some(shape)), Some(Some(resolved))) = (shapes.get(index), resolved.get(index))
        else {
            continue;
        };
        let integral = if (matches!(
            chart,
            Chart::Procedural(_) | Chart::Canal(_) | Chart::Nurbs(_)
        ) || chart.elliptic())
            && resolved.net_shift != [0, 0]
            || !shape.integral_exact
        {
            loop_integral(eval, chart, resolved, region.base, scale)?
        } else {
            shape.integral
        };
        let turns = f64::from(resolved.net_shift[0]);
        let rebase = match period {
            Some(period)
                if turns != 0.0
                    && !matches!(
                        chart,
                        Chart::Procedural(_) | Chart::Canal(_) | Chart::Nurbs(_)
                    )
                    && !chart.elliptic() =>
            {
                (antiderivative(chart, integral.base)? - antiderivative(chart, region.base)?)
                    * period
                    * turns
            }
            _ => 0.0,
        };
        value += member.factor * (integral.value + rebase);
        numeric_error += integral.error;
    }
    if region.exterior != 0.0 {
        let domain = domain_area(eval, chart, scale)?;
        value += region.exterior * domain.value;
        numeric_error += domain.numeric_error;
    }
    Ok(Area {
        value,
        numeric_error,
    })
}

/// The area of a region on a closed domain: each loop by its factor from
/// the region's base, plus `W·|I|` for each interval `I` of the upper edge
/// in the region, where `W = G(base) − G(base + span)` is the area of one
/// unit of `u`.
fn closed_region_area(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    region: &Region,
    closed: &ClosedRegion,
    resolved: &[Option<&ResolvedLoop<'_>>],
    scale: f64,
) -> Measure<Area> {
    let Some(span) = chart.closed_span() else {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::RegionDomainUnsupported,
            None,
            "the carrier has no closed domain",
        ));
    };
    let mut value = 0.0_f64;
    let mut numeric_error = 0.0_f64;
    for (index, member) in region.loops.iter().enumerate() {
        if member.factor == 0.0 {
            continue;
        }
        let Some(Some(resolved)) = resolved.get(index) else {
            continue;
        };
        let cut = closed.wrap.as_ref().map(|wrap| LoopCut {
            period: wrap.period,
            breaks: wrap.breaks.get(index).map_or(&[], Vec::as_slice),
        });
        let integral = cut_loop_integral(eval, chart, resolved, region.base, cut, scale)?;
        value += member.factor * integral.value;
        numeric_error += integral.error;
    }
    let width = antiderivative(chart, region.base)? - antiderivative(chart, region.base + span)?;
    let top: f64 = closed.top.iter().map(|[start, end]| end - start).sum();
    value += width * top;
    Ok(Area {
        value,
        numeric_error,
    })
}

#[cfg(test)]
mod tests {
    use super::loop_integral;
    use crate::boundary::piece::Piece;
    use crate::boundary::{LoopKind, ResolvedLoop};
    use crate::budget::PassAllowance;
    use crate::canonical::surface::{Chart, ConeChart};
    use crate::context::Eval;
    use crate::test_support::builders::service_context;
    use cadmpeg_ir::math::{Point3, Vector3};

    #[test]
    fn elliptic_cylinder_area_uses_the_surface_density() {
        let chart = Chart::Cone(ConeChart {
            origin: Point3::new(0.0, 0.0, 0.0),
            e1: Vector3::new(1.0, 0.0, 0.0),
            e2: Vector3::new(0.0, 1.0, 0.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            rho0: 2.0,
            tau: 0.0,
            ratio: 0.5,
            h: 1.0,
        });
        let corners = [
            [0.0, 0.0],
            [std::f64::consts::TAU, 0.0],
            [std::f64::consts::TAU, 3.0],
            [0.0, 3.0],
        ];
        let boundary = ResolvedLoop {
            kind: LoopKind::Ring,
            pieces: (0..4)
                .map(|i| {
                    Piece::segment(
                        corners[i],
                        corners[(i + 1) % 4],
                        Point3::new(0.0, 0.0, 0.0),
                        false,
                    )
                })
                .collect(),
            net_shift: [0, 0],
            max_gap: 0.0,
            off_surface: 0.0,
            deviations: Vec::new(),
            directed: true,
            pcurve_order: Vec::new(),
        };
        let ir = cadmpeg_ir::CadIr::empty();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 26);
        let work = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &work,
        };
        let area = loop_integral(&eval, &chart, &boundary, 0.0, 10.0).unwrap();
        // The ellipse perimeter is 8 E(3/4), with E the complete elliptic integral.
        let expected = 3.0 * 9.688_448_220_547_675;
        assert!((area.value - expected).abs() <= area.error + 1.0e-9);
    }

    #[test]
    fn loop_integral_for_classification_matches_exact_sign_and_degeneracy() {
        use super::loop_integral_for_classification;
        use crate::canonical::placement::Placement;
        use crate::canonical::surface::NurbsChart;
        use crate::test_support::builders::Builder;
        use crate::tolerance::LOOP_DEGENERATE_RELATIVE_AREA;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::topology::{BodyKind, Sense};

        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        let x = f64::from(i) * 2.0;
                        let y = f64::from(j) * 2.0;
                        let z = 0.8 * (x * 0.7).sin() * (y * 0.5).cos();
                        ([x, y, z], 1.0 + 0.1 * f64::from((i + j) % 3))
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
            panic!("a NURBS surface");
        };
        let chart = Chart::Nurbs(NurbsChart::new(surface, Placement::identity()).expect("chart"));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 28);
        let work = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &work,
        };

        let make_loop = |corners: &[[f64; 2]]| ResolvedLoop {
            kind: LoopKind::Ring,
            pieces: (0..corners.len())
                .map(|i| {
                    Piece::segment(
                        corners[i],
                        corners[(i + 1) % corners.len()],
                        Point3::new(0.0, 0.0, 0.0),
                        false,
                    )
                })
                .collect(),
            net_shift: [0, 0],
            max_gap: 0.0,
            off_surface: 0.0,
            deviations: Vec::new(),
            directed: true,
            pcurve_order: Vec::new(),
        };

        let degenerate =
            |val: f64, diag: f64| val.abs() <= LOOP_DEGENERATE_RELATIVE_AREA * diag * diag;

        // 1. CCW and CW smooth loops: coarse certifies without exact fallback.
        let ccw = make_loop(&[[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]]);
        let cw = make_loop(&[[0.1, 0.1], [0.1, 0.9], [0.9, 0.9], [0.9, 0.1]]);
        for (lp, expect_pos) in [(&ccw, true), (&cw, false)] {
            let scale = 8.0;
            let exact = loop_integral(&eval, &chart, lp, 0.1, scale).expect("exact");
            let (cls, used_exact) =
                loop_integral_for_classification(&eval, &chart, lp, 0.1, scale).expect("cls");
            assert!(
                !used_exact,
                "smooth non-degenerate loop should certify coarse"
            );
            assert_eq!(cls.value > 0.0, expect_pos);
            assert_eq!(cls.value > 0.0, exact.value > 0.0);
            assert_eq!(degenerate(cls.value, scale), degenerate(exact.value, scale));
        }

        // 2. Near-degenerate sliver loops (~1e-13 * diag^2 and ~1e-11 * diag^2):
        //    below threshold must fall back to exact; above threshold matches sign and non-degeneracy.
        let sliver_below = make_loop(&[
            [0.2, 0.2],
            [0.8, 0.2],
            [0.8, 0.2 + 1.0e-13],
            [0.2, 0.2 + 1.0e-13],
        ]);
        let exact_below = loop_integral(&eval, &chart, &sliver_below, 0.2, 6.0).expect("exact");
        let (cls_below, used_exact_below) =
            loop_integral_for_classification(&eval, &chart, &sliver_below, 0.2, 6.0).expect("cls");
        assert!(
            used_exact_below,
            "below-threshold sliver must fall back to exact"
        );
        assert_eq!(cls_below.value.to_bits(), exact_below.value.to_bits());
        assert!(degenerate(cls_below.value, 6.0));

        let sliver_above = make_loop(&[
            [0.2, 0.2],
            [0.8, 0.2],
            [0.8, 0.2 + 1.0e-11],
            [0.2, 0.2 + 1.0e-11],
        ]);
        let exact_above = loop_integral(&eval, &chart, &sliver_above, 0.2, 6.0).expect("exact");
        let (cls_above, used_exact_above) =
            loop_integral_for_classification(&eval, &chart, &sliver_above, 0.2, 6.0).expect("cls");
        assert_eq!(cls_above.value > 0.0, exact_above.value > 0.0);
        assert_eq!(
            degenerate(cls_above.value, 6.0),
            degenerate(exact_above.value, 6.0)
        );
        if used_exact_above {
            assert_eq!(cls_above.value.to_bits(), exact_above.value.to_bits());
        }

        // 3. Symmetric self-intersecting bowtie on a flat NURBS surface: exact cancellation
        //    must fail the coarse certificate and fall back to exact.
        let mut flat_builder = Builder::new();
        let flat_rows: Vec<Vec<([f64; 3], f64)>> = (0..2)
            .map(|i| {
                (0..2)
                    .map(|j| ([f64::from(i) * 6.0, f64::from(j) * 6.0, 0.0], 1.0))
                    .collect()
            })
            .collect();
        let flat_patch = flat_builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &flat_rows,
        );
        flat_builder.face(&flat_patch, Sense::Forward, &[], false);
        let flat_ir = flat_builder.finish(BodyKind::Sheet);
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(flat_surf)) =
            &flat_ir.geometry.surfaces[0].geometry
        else {
            panic!("flat nurbs");
        };
        let flat_chart =
            Chart::Nurbs(NurbsChart::new(flat_surf, Placement::identity()).expect("flat chart"));
        let flat_index = cadmpeg_ir::index::ModelIndex::new_model_only(&flat_ir);
        let flat_eval = Eval {
            ctx: &ctx,
            index: &flat_index,
            work: &work,
        };
        let bowtie = make_loop(&[[0.2, 0.2], [0.8, 0.8], [0.8, 0.2], [0.2, 0.8]]);
        let exact_bow = loop_integral(&flat_eval, &flat_chart, &bowtie, 0.2, 6.0).expect("exact");
        let (cls_bow, used_exact_bow) =
            loop_integral_for_classification(&flat_eval, &flat_chart, &bowtie, 0.2, 6.0)
                .expect("cls");
        assert!(used_exact_bow, "cancelling bowtie must fall back to exact");
        assert_eq!(cls_bow.value.to_bits(), exact_bow.value.to_bits());
        assert_eq!(
            degenerate(cls_bow.value, 6.0),
            degenerate(exact_bow.value, 6.0)
        );
    }
}
