// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI};

use cadmpeg_core::decode::test_support::service_decode_context;

use super::super::{DefiningRole, PlanarCurve};
use crate::design::stated_relation::CurvePoint;
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::Point2;
use crate::scalar::{Angle, FiniteReal, PositiveLength};
use crate::units::{FinitePoint2, UnitVector2};

fn at(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).unwrap()
}

fn length(value: f64) -> PositiveLength {
    PositiveLength::new(value).unwrap()
}

fn direction(angle: f64) -> UnitVector2 {
    UnitVector2::new([angle.cos(), angle.sin()]).unwrap()
}

fn ellipse(range: Option<[f64; 2]>) -> PlanarCurve {
    PlanarCurve::Ellipse {
        center: at(1.0, 2.0),
        major: direction(FRAC_PI_2),
        radii: [length(4.0), length(3.0)],
        range: range.map(|range| range.map(|angle| Angle::new(angle).unwrap())),
    }
}

fn spline(knots: Vec<f64>, weights: Option<Vec<f64>>, periodic: bool) -> PlanarCurve {
    let poles = vec![
        Point2::new(0.0, 0.0),
        Point2::new(2.0, 4.0),
        Point2::new(6.0, 4.0),
        Point2::new(8.0, 0.0),
    ];
    PlanarCurve::Nurbs(PcurveNurbs::from_lanes(2, knots, poles, weights, periodic).unwrap())
}

#[track_caller]
fn assert_ends(curve: &PlanarCurve, expected: [[f64; 2]; 2]) {
    let ends = curve.ends().expect("two ends");
    for (end, [u, v]) in ends.into_iter().zip(expected) {
        assert!((end.u - u).hypot(end.v - v) < 1e-12, "{end:?}");
    }
    let ctx = service_decode_context();
    assert_eq!(curve.evaluated_ends(&ctx).unwrap(), Some(ends));
    assert_eq!(
        [DefiningRole::Start, DefiningRole::End].map(|role| curve.role_point(&role)),
        ends.map(Some)
    );
}

#[test]
fn a_bounded_curve_starts_and_ends_where_its_parameters_say() {
    assert_ends(
        &PlanarCurve::Line {
            start: at(1.0, 2.0),
            end: at(3.0, 5.0),
        },
        [[1.0, 2.0], [3.0, 5.0]],
    );
    assert_ends(
        &PlanarCurve::Arc {
            center: at(1.0, 2.0),
            radius: length(2.0),
            start: Angle::new(FRAC_PI_6).unwrap(),
            end: Angle::new(PI).unwrap(),
        },
        [[1.0 + 3.0_f64.sqrt(), 3.0], [-1.0, 2.0]],
    );
    // The major axis is vertical, so the minor one points to -u.
    assert_ends(&ellipse(Some([0.0, FRAC_PI_2])), [[1.0, 6.0], [-2.0, 2.0]]);
    // Two units off the axis of a parabola of focal length 1, the curve is
    // one unit from the tangent at its vertex.
    assert_ends(
        &PlanarCurve::Parabola {
            vertex: at(1.0, 2.0),
            axis: direction(0.0),
            focal: length(1.0),
            range: Some([-2.0, 0.0].map(|value| FiniteReal::new(value).unwrap())),
        },
        [[2.0, 0.0], [1.0, 2.0]],
    );
    let quarter = 1.25_f64.acosh();
    assert_ends(
        &PlanarCurve::Hyperbola {
            center: at(1.0, 2.0),
            major: direction(0.0),
            radii: [length(4.0), length(3.0)],
            range: Some([0.0, quarter].map(|value| FiniteReal::new(value).unwrap())),
        },
        [[5.0, 2.0], [6.0, 4.25]],
    );
}

#[test]
fn a_closed_or_unbounded_curve_has_no_ends() {
    let ctx = service_decode_context();
    let circle = PlanarCurve::Circle {
        center: at(1.0, 2.0),
        radius: length(2.0),
    };
    let line = PlanarCurve::InfiniteLine {
        through: at(0.0, 0.0),
        direction: direction(0.0),
    };
    for (curve, closes) in [
        (circle, true),
        (ellipse(None), true),
        (line, false),
        (PlanarCurve::Point(at(1.0, 2.0)), false),
    ] {
        assert_eq!(curve.closes(), closes);
        assert_eq!(curve.ends(), None);
        assert_eq!(curve.evaluated_ends(&ctx).unwrap(), None);
    }
}

#[test]
fn a_clamped_spline_ends_at_its_outer_poles() {
    let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0];
    for weights in [None, Some(vec![0.3, 1.0, 1.0, 0.7])] {
        let curve = spline(knots.clone(), weights, false);
        assert_ends(&curve, [[0.0, 0.0], [8.0, 0.0]]);
        assert!(!curve.closes());
    }
}

#[test]
fn an_unclamped_spline_is_evaluated_at_the_ends_of_its_domain() {
    let ctx = service_decode_context();
    let curve = spline((0..7).map(f64::from).collect(), None, false);
    assert_eq!(curve.ends(), None);
    // A uniform quadratic passes the middle of each side of its polygon.
    assert_eq!(
        curve.evaluated_ends(&ctx).unwrap(),
        Some([at(1.0, 2.0), at(7.0, 2.0)])
    );
}

#[test]
fn a_spline_clamped_at_one_end_keeps_that_pole() {
    let ctx = service_decode_context();
    let curve = spline(vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0], None, false);
    assert_eq!(curve.ends(), None);
    assert_eq!(
        curve.evaluated_ends(&ctx).unwrap(),
        Some([at(0.0, 0.0), at(7.0, 2.0)])
    );
}

#[test]
fn a_periodic_spline_closes_and_names_its_seam() {
    let ctx = service_decode_context();
    let curve = spline((0..7).map(f64::from).collect(), None, true);
    assert!(curve.closes());
    assert_eq!(curve.ends(), None);
    assert_eq!(curve.evaluated_ends(&ctx).unwrap(), None);
    assert_eq!(
        curve.evaluated_point(&ctx, CurvePoint::Start).unwrap(),
        Some(at(1.0, 2.0))
    );
}

#[test]
fn a_conic_with_a_center_names_it() {
    let ctx = service_decode_context();
    let center = Some(at(1.0, 2.0));
    for curve in [ellipse(None), ellipse(Some([0.0, 1.0]))] {
        assert_eq!(curve.center(), center);
        assert_eq!(
            curve.evaluated_point(&ctx, CurvePoint::Center).unwrap(),
            center
        );
        assert_eq!(curve.role_point(&DefiningRole::Center), center);
    }
    assert_eq!(PlanarCurve::Point(at(1.0, 2.0)).center(), None);
}

/// THROWAWAY: the formulas that the shared functions replace.
#[test]
fn throwaway_old_and_new_formulas_agree() {
    use crate::geometry::pcurve::evaluator::PcurveEvaluatorLanes;
    use crate::math::planar::ccw_range;
    use std::f64::consts::TAU;
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = |low: f64, high: f64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        low + (high - low) * ((state >> 12) as f64 / (1_u64 << 52) as f64)
    };
    let mut worst_end = 0.0_f64;
    let mut worst_angle = 0.0_f64;
    let mut edges = vec![];
    for a in [0.0, FRAC_PI_2, PI, -PI, -FRAC_PI_2, TAU, 3.0 * TAU] {
        for b in [0.0, FRAC_PI_2, PI, -PI, -FRAC_PI_2, TAU, 3.0 * TAU] {
            edges.push([1.0, 2.0, 3.0, a, b]);
        }
    }
    for index in 0..200_000 {
        let [cu, cv, r, a, b] = edges.get(index).copied().unwrap_or_else(|| {
            let scale = 10.0_f64.powf(next(-3.0, 5.0));
            [
                next(-scale, scale),
                next(-scale, scale),
                next(1.0e-3, 1.0) * scale,
                next(-7.0, 7.0),
                next(-7.0, 7.0),
            ]
        });
        let arc = PlanarCurve::Arc {
            center: at(cu, cv),
            radius: length(r),
            start: Angle::new(a).unwrap(),
            end: Angle::new(b).unwrap(),
        };
        let size = cu.abs().max(cv.abs()).max(r).max(1.0e-3);
        let ends = arc.ends().unwrap().map(FinitePoint2::get);
        for (end, angle) in ends.into_iter().zip([a, b]) {
            let old = [cu + r * angle.cos(), cv + r * angle.sin()];
            let fused = [r.mul_add(angle.cos(), cu), r.mul_add(angle.sin(), cv)];
            for old in [old, fused] {
                worst_end = worst_end
                    .max((old[0] - end.u).abs() / size)
                    .max((old[1] - end.v).abs() / size);
            }
        }
        let (from, to) = (ends[0], ends[1]);
        let start = (from.v - cv).atan2(from.u - cu);
        let mut end = (to.v - cv).atan2(to.u - cu);
        while end <= start {
            end += TAU;
        }
        let new = ccw_range(Point2::new(cu, cv), from, to).unwrap();
        // At the branch cut or at one direction both ways differ by a turn.
        let differs = (new[0].get() - start).abs().max((new[1].get() - end).abs());
        if (differs - TAU).abs() < 1.0e-9 {
            assert!(
                (start.abs() - PI).abs() < 1.0e-9
                    || ((end - start) - TAU).abs() < 1.0e-9
                    || (end - start) < 1.0e-9,
                "{start} {end} {new:?}"
            );
        } else {
            worst_angle = worst_angle.max(differs);
        }
        let turned = start + (end - start).rem_euclid(TAU);
        assert!((turned - end).abs() < 1.0e-9 || (end - start - TAU).abs() < 1.0e-9);
    }
    assert!(worst_end < 1.0e-15 * 4.0, "{worst_end}");
    assert!(worst_angle < 1.0e-14, "{worst_angle}");
    let mut worst = 0.0_f64;
    let ctx = &service_decode_context();
    {
        for index in 0..20_000 {
            let clamped = index % 2 == 0;
            let mut knots = [0.0; 9].to_vec();
            for knot in 1..9 {
                knots[knot] = knots[knot - 1] + next(0.1, 1.0);
            }
            if clamped {
                knots[1] = knots[0];
                knots[2] = knots[0];
                knots[3] = knots[0];
                knots[5] = knots[8];
                knots[6] = knots[8];
                knots[7] = knots[8];
                if knots[4] <= knots[3] || knots[4] >= knots[5] {
                    continue;
                }
            }
            let poles = (0..5)
                .map(|_| Point2::new(next(-9.0, 9.0), next(-9.0, 9.0)))
                .collect::<Vec<_>>();
            let weights = (index % 3 == 0).then(|| (0..5).map(|_| next(0.2, 3.0)).collect());
            let curve =
                PcurveNurbs::from_lanes(3, knots.clone(), poles.clone(), weights, false).unwrap();
            let lanes = PcurveEvaluatorLanes::new(curve.pole_rows());
            let old = [knots[3], knots[5]].map(|parameter| {
                crate::eval::finite_or_refusal(crate::eval::nurbs_pcurve_uv(
                    ctx,
                    3,
                    curve.knots(),
                    lanes.points(),
                    lanes.weights(),
                    parameter,
                ))
                .unwrap()
                .unwrap()
            });
            let new = PlanarCurve::Nurbs(curve)
                .evaluated_ends(ctx)
                .unwrap()
                .unwrap();
            if clamped {
                assert_eq!(new[0].get(), poles[0]);
                assert_eq!(new[1].get(), poles[4]);
            }
            for (old, new) in old.into_iter().zip(new) {
                worst = worst.max((old.u - new.u).abs()).max((old.v - new.v).abs());
            }
        }
    }
    assert!(worst < 1.0e-14, "{worst}");
    println!("ends {worst_end:e} angles {worst_angle:e} splines {worst:e}");
}
