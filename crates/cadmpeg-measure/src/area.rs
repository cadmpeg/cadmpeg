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

use crate::boundary::piece::Piece;
use crate::boundary::ResolvedLoop;
use crate::canonical::column::Column;
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::quadrature::{integrate, Target};
use crate::reason::UnavailableReason;
use crate::region::{ClosedRegion, LoopIntegral, LoopShape, Region};
use crate::tolerance::QUADRATURE_ACCEPTANCE_RELATIVE;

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
            if off > distance(&knots, sample.uv[axis]) {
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

/// `∫_from^to |N(u, s)| ds` along a `v`-isoline and its error estimate.
fn inner(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    u: f64,
    [from, to]: [f64; 2],
    scale: f64,
) -> Measure<(f64, f64)> {
    let column = Column::new(eval, chart, u)?;
    if let Some((value, error)) = affine_area(eval, &column, [from, to])? {
        return Ok((value, error));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.v_breaks(), nurbs.width(0)),
        _ => (Vec::new(), 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut density = |s: f64| -> Measure<[f64; 1]> { Ok([column.normal(eval, s)?.norm()]) };
    let integral = integrate(
        &mut charge,
        &mut density,
        from,
        to,
        &breaks,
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

/// `∫_from^to |N| ds` on a column whose isoline is affine in its parameter,
/// as the closed form of the square root of a quadratic.
fn affine_area(
    eval: &Eval<'_, '_>,
    column: &Column<'_, '_>,
    [from, to]: [f64; 2],
) -> Measure<Option<(f64, f64)>> {
    let Some(affine) = column.affine() else {
        return Ok(None);
    };
    let area = affine.area(from, to);
    if area.is_some() {
        eval.charge(2)?;
    }
    Ok(area)
}

/// `∫_from^to |N(s, v)| ds` along a `u`-isoline of a NURBS chart and its
/// error estimate.
fn inner_across(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    v: f64,
    [from, to]: [f64; 2],
    scale: f64,
) -> Measure<(f64, f64)> {
    let row = Column::across(eval, chart, v)?;
    if let Some((value, error)) = affine_area(eval, &row, [from, to])? {
        return Ok((value, error));
    }
    let (breaks, width) = match chart {
        Chart::Nurbs(nurbs) => (nurbs.u_breaks(), nurbs.width(1)),
        _ => (Vec::new(), 1.0),
    };
    let mut charge = |units| eval.charge(units);
    let mut density = |s: f64| -> Measure<[f64; 1]> { Ok([row.normal(eval, s)?.norm()]) };
    let integral = integrate(
        &mut charge,
        &mut density,
        from,
        to,
        &breaks,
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
    let mut value = 0.0_f64;
    let mut error = 0.0_f64;
    let mut swept = 0.0_f64;
    for (position, piece) in resolved.pieces.iter().enumerate() {
        let bridge = Bridge::of(eval, chart, &resolved.pieces, position)?;
        let mut charge = |units| eval.charge(units);
        let mut density = |t: f64| -> Measure<[f64; 3]> {
            let sample = piece.sample(eval, chart, t)?;
            let swept = bridge.swept(eval, chart, t, sample.uv, sample.swept)?;
            if let Some(u0) = along_u {
                if sample.duv[1] == 0.0 {
                    return Ok([0.0, 0.0, swept]);
                }
                let (row, row_error) =
                    inner_across(eval, chart, sample.uv[1], [u0, sample.uv[0]], scale)?;
                return Ok([row * sample.duv[1], row_error * sample.duv[1].abs(), swept]);
            }
            if sample.duv[0] == 0.0 {
                return Ok([0.0, 0.0, swept]);
            }
            let (column, column_error) =
                inner(eval, chart, sample.uv[0], [base, sample.uv[1]], scale)?;
            Ok([
                -column * sample.duv[0],
                column_error * sample.duv[0].abs(),
                swept,
            ])
        };
        let integral = integrate(
            &mut charge,
            &mut density,
            piece.t0,
            piece.t1,
            &crate::flux::outer_breaks(eval, chart, piece)?,
            target,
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
                    inner_across(eval, chart, v, [u0, u], scale).map(|(row, _)| row)
                })?,
                None => bridge.ends(0, |[u, v]| {
                    inner(eval, chart, u, [base, v], scale).map(|(column, _)| column)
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
    let mut charge = |units| eval.charge(units);
    let mut integrand = |u: f64| -> Measure<[f64; 2]> {
        let (column, column_error) = inner(eval, chart, u, v, scale)?;
        Ok([column, column_error])
    };
    let integral = integrate(
        &mut charge,
        &mut integrand,
        u0,
        u1,
        &nurbs.u_breaks(),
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
            && resolved.net_shift[0] != 0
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
}
