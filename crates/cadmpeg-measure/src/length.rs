// SPDX-License-Identifier: Apache-2.0
//! Edge lengths.
//!
//! A line's parameter is arc length times the placement scale and a circle's
//! is angle, so both have closed forms. Every other curve integrates `|C'|`
//! by adaptive quadrature.

use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};

use crate::canonical::curve::{CurveChart, CurveShape};
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::quadrature::{gauss_kronrod_nodes, integrate, integrate_panels, Target, NODES};
use crate::reason::UnavailableReason;
use crate::value::Method;

/// The length of a curve interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Length {
    pub(crate) value: f64,
    pub(crate) numeric_error: f64,
    pub(crate) method: Method,
}

/// Exact piecewise chord length of a degree-1 polynomial NURBS curve over
/// `[low, high]`, returning `Ok(None)` when outside its unwrapped domain or
/// non-finite.
fn linear_polynomial_nurbs_length(
    eval: &Eval<'_, '_>,
    chart: &CurveChart<'_>,
    nurbs: &NurbsCurve,
    [low, high]: [f64; 2],
) -> Measure<Option<Length>> {
    if nurbs.degree() != 1 || nurbs.periodic() {
        return Ok(None);
    }
    let NurbsPoles3::Polynomial { points } = nurbs.pole_rows() else {
        return Ok(None);
    };
    let knots = nurbs.knots();
    let count = points.len();
    if count < 2 || knots.len() < count + 2 {
        return Ok(None);
    }
    let (dom_lo, dom_hi) = (knots[1], knots[count]);
    if !(low.is_finite()
        && high.is_finite()
        && dom_lo.is_finite()
        && dom_hi.is_finite()
        && low >= dom_lo
        && high <= dom_hi)
    {
        return Ok(None);
    }
    if low == high {
        return Ok(Some(Length {
            value: 0.0,
            numeric_error: 0.0,
            method: Method::BoundaryQuadrature,
        }));
    }
    let mut total = 0.0_f64;
    let mut mag = 0.0_f64;
    for i in 1..count {
        let (k0, k1) = (knots[i], knots[i + 1]);
        let (a, b) = (k0.max(low), k1.min(high));
        if a >= b {
            continue;
        }
        let width = k1 - k0;
        if !(width.is_finite() && width > 0.0) {
            return Ok(None);
        }
        // Preserve the exact work charge of the 15-node degree-1 NURBS span
        // quadrature this closed form replaces: 15 * (1 + (1 + 1) * (1 + 2)).
        eval.charge(NODES * (1 + 2 * 3))?;
        let p0 = points[i - 1].get();
        let p1 = points[i].get();
        let seg = ((b - a) / width) * chart.placement.vector(p1.vector_from(p0)).norm();
        if !seg.is_finite() {
            return Ok(None);
        }
        total += seg;
        mag += seg.abs();
    }
    if !(total.is_finite() && mag.is_finite()) {
        return Ok(None);
    }
    Ok(Some(Length {
        value: total,
        numeric_error: 16.0 * f64::EPSILON * mag,
        method: Method::BoundaryQuadrature,
    }))
}

/// The length of `chart` between `start` and `end`. `scale` is the length
/// the quadrature target is relative to.
pub(crate) fn curve_length(
    eval: &Eval<'_, '_>,
    chart: &CurveChart<'_>,
    [start, end]: [f64; 2],
    scale: f64,
) -> Measure<Length> {
    let span = (end - start).abs();
    match &chart.shape {
        CurveShape::Line { direction, .. } => Ok(Length {
            value: span * direction.norm(),
            numeric_error: 0.0,
            method: Method::ClosedForm,
        }),
        CurveShape::Conic { major, minor, .. } if major == minor => Ok(Length {
            value: span * major,
            numeric_error: 0.0,
            method: Method::ClosedForm,
        }),
        CurveShape::Degenerate { .. } => Ok(Length {
            value: 0.0,
            numeric_error: 0.0,
            method: Method::ClosedForm,
        }),
        CurveShape::Conic { .. } | CurveShape::Evaluated => {
            let (low, high) = (start.min(end), start.max(end));
            if let Some(nurbs) = chart.nurbs() {
                if let Some(length) =
                    linear_polynomial_nurbs_length(eval, chart, nurbs, [low, high])?
                {
                    return Ok(length);
                }
                if matches!(nurbs.degree(), 2..=3) {
                    let mut charge = |units| eval.charge(units);
                    let mut eval_panel = |a: f64, b: f64| -> Measure<[[f64; 1]; NODES]> {
                        let xs = gauss_kronrod_nodes(a, b);
                        if let Some(speeds) = chart.sample_speeds_batch::<NODES>(eval, &xs)? {
                            return Ok(speeds.map(|s| [s]));
                        }
                        let mut out = [[0.0; 1]; NODES];
                        for (slot, &t) in out.iter_mut().zip(&xs) {
                            *slot = [chart.tangent(eval, t)?.norm()];
                        }
                        Ok(out)
                    };
                    let integral = integrate_panels(
                        &mut charge,
                        &mut eval_panel,
                        low,
                        high,
                        &chart.breaks(),
                        Target::outer([scale]),
                    )?;
                    if !integral.converged {
                        return Err(MeasureFailure::unavailable(
                            UnavailableReason::QuadratureNotConverged,
                            Some(chart.id()),
                            "the length quadrature did not converge",
                        ));
                    }
                    return Ok(Length {
                        value: integral.value[0],
                        numeric_error: integral.error[0],
                        method: Method::BoundaryQuadrature,
                    });
                }
            }
            let mut charge = |units| eval.charge(units);
            let mut speed = |t: f64| -> Measure<[f64; 1]> { Ok([chart.tangent(eval, t)?.norm()]) };
            let integral = integrate(
                &mut charge,
                &mut speed,
                low,
                high,
                &chart.breaks(),
                Target::outer([scale]),
            )?;
            if !integral.converged {
                return Err(MeasureFailure::unavailable(
                    UnavailableReason::QuadratureNotConverged,
                    Some(chart.id()),
                    "the length quadrature did not converge",
                ));
            }
            Ok(Length {
                value: integral.value[0],
                numeric_error: integral.error[0],
                method: Method::BoundaryQuadrature,
            })
        }
        CurveShape::Unsupported(reason) => Err(MeasureFailure::unavailable(
            *reason,
            Some(chart.id()),
            "the curve has no parameterization",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::curve_length;
    use crate::budget::{PassAllowance, WorkProfile};
    use crate::canonical::curve::CurveChart;
    use crate::canonical::placement::Placement;
    use crate::context::Eval;
    use crate::quadrature::{integrate, Target};
    use crate::test_support::builders::service_context;
    use crate::value::Method;
    use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3, WeightedPole3};
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::CurveId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::NonZeroReal;

    fn make_curve(geometry: NurbsCurve) -> Curve {
        Curve {
            id: CurveId::mint("test:length:curve#c1").unwrap(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(geometry)),
            parameter_range: None,
            source_object: None,
        }
    }

    #[test]
    fn nurbs_curve_length_fast_paths_match_scalar_quadrature_within_1e12() {
        let polyline = NurbsCurve::new(
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            NurbsPoles3::Polynomial {
                points: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(3.0, 4.0, 0.0),
                    Point3::new(3.0, 4.0, 12.0),
                ],
            },
            false,
        )
        .unwrap();
        let cubic = NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 0.4, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::Rational {
                points: vec![
                    WeightedPole3 {
                        point: Point3::new(1.0, 2.0, 0.0),
                        weight: NonZeroReal::new(1.0).unwrap(),
                    },
                    WeightedPole3 {
                        point: Point3::new(2.0, 4.0, 1.0),
                        weight: NonZeroReal::new(2.0).unwrap(),
                    },
                    WeightedPole3 {
                        point: Point3::new(4.0, 3.0, 2.0),
                        weight: NonZeroReal::new(0.8).unwrap(),
                    },
                    WeightedPole3 {
                        point: Point3::new(6.0, 5.0, 1.5),
                        weight: NonZeroReal::new(1.5).unwrap(),
                    },
                    WeightedPole3 {
                        point: Point3::new(8.0, 2.0, 3.0),
                        weight: NonZeroReal::new(1.0).unwrap(),
                    },
                ],
            },
            false,
        )
        .unwrap();
        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let ctx = service_context();
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        let pass = PassAllowance::new(WorkProfile::Desktop.pass_allowance(1).unwrap());
        let slice = pass.face_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &index,
            work: &slice,
        };
        let placed = Placement::of(
            cadmpeg_ir::transform::Transform::affine([
                [0.6, -0.8, 0.0, 5.0],
                [0.8, 0.6, 0.0, -3.0],
                [0.0, 0.0, 1.0, 2.0],
            ])
            .unwrap(),
        )
        .unwrap();

        for (nurbs, interval, expected_opt) in [
            (polyline, [0.25, 0.75], Some(2.5 + 6.0)),
            (cubic, [0.1, 0.9], None),
        ] {
            let curve = make_curve(nurbs);
            let chart = CurveChart::new(&curve, placed).unwrap();
            let got = curve_length(&eval, &chart, interval, 10.0).unwrap();
            assert_eq!(got.method, Method::BoundaryQuadrature);
            let want = if let Some(exact) = expected_opt {
                exact
            } else {
                let mut charge = |u| eval.charge(u);
                let mut speed = |t: f64| Ok([chart.tangent(&eval, t)?.norm()]);
                integrate(
                    &mut charge,
                    &mut speed,
                    interval[0],
                    interval[1],
                    &chart.breaks(),
                    Target::outer([10.0]),
                )
                .unwrap()
                .value[0]
            };
            assert!(
                (got.value - want).abs() <= 1.0e-12 * want.abs().max(1.0),
                "got={} want={want}",
                got.value
            );
        }
    }
}
