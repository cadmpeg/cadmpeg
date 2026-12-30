// SPDX-License-Identifier: Apache-2.0

use super::super::*;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::scalar::FinitePoint3;

#[test]
fn periodic_circle_inverse_refuses_nonfinite_seeds() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let circle = SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("unit circle is valid"),
        );
        for seed in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                closest_periodic_analytic_curve_parameter_with_budget(
                    &circle,
                    Point3::new(1.0, 0.0, 0.0),
                    Some(seed),
                    &GeometryWorkBudget::from_context(geometry_ctx, 100),
                ),
                None
            );
        }
    });
}

#[test]
fn numerical_0922_contact_inverse_ignores_knot_units() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let id = SurfaceId::mint("nx:test:surface#1").unwrap();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                id.clone(),
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                            Point3::new(0., 0., 0.),
                            Vector3::new(0., 0., 1.),
                            Vector3::new(1., 0., 0.),
                        )
                        .unwrap(),
                    ),
                ),
            ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        for d in [1., 1e9] {
            let p = PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![0., 0., d, d],
                    vec![Point2::new(0., 0.), Point2::new(1., 0.)],
                    None,
                    false,
                )
                .unwrap(),
            };
            let t = closest_contact_pcurve_parameter_with_geometry_and_budget(
                &index,
                &id,
                &p,
                Point3::new(0.3, 0., 0.),
                None,
                &GeometryWorkBudget::from_context(geometry_ctx, 100_000),
            )
            .unwrap()
            .unwrap();
            let hit = cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &p,
                t,
            )
            .unwrap();
            println!("plane contact domain{d:e}: parameter{t:e}, hit{hit:?}");
            assert!((hit.u - 0.3).abs() < 1e-14);
        }
    });
}
fn closest_on_ellipse(major: f64, minor: f64, query: Point3) -> Option<f64> {
    let g = SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
            major,
            minor,
        )
        .unwrap(),
    );
    crate::test_support::with_decode_context(|geometry_ctx| {
        closest_periodic_analytic_curve_parameter_with_budget(
            &g,
            query,
            None,
            &GeometryWorkBudget::from_context(geometry_ctx, 10000),
        )
    })
}

#[test]
fn numerical_0922_large_ellipse_keeps_inverse() {
    for scale in [1., 1e200] {
        let r = closest_on_ellipse(scale, 0.5 * scale, Point3::new(scale, 0., 0.));
        println!(
            "ellipse axes ({scale:e}, {}), exact major tip: {r:?}",
            scale * 0.5
        );
        assert_eq!(r, Some(0.));
    }
}

#[test]
fn numerical_0922_far_ellipse_query_keeps_inverse() {
    let r = closest_on_ellipse(2., 1., Point3::new(2., 0., 1e200));
    println!("ordinary ellipse with query z1e200: {r:?}");
    assert_eq!(r, Some(0.));
}

#[track_caller]
fn invert_quadratic_point(
    knots: Vec<f64>,
    poles: [Point3; 3],
    parameter: f64,
) -> (NurbsCurve, FinitePoint3, f64, f64) {
    let curve = NurbsCurve::from_lanes(2, knots, poles.to_vec(), None, false).unwrap();
    let point_at = |parameter| {
        cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve,
            parameter,
        )
        .unwrap()
    };
    let target = point_at(parameter);
    let p = crate::test_support::with_decode_context(|geometry_ctx| {
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 100_000);
        closest_nurbs_curve_parameter_with_budget(&curve, target.get(), None, &budget).unwrap()
    });
    let residual = point_at(p).distance(target.get());
    (curve, target, p, residual)
}

#[test]
fn numerical_0922b_unclamped_curve_inverse() {
    for knots in [vec![0., 0., 0., 1., 1., 1.], vec![-2., -1., 0., 1., 2., 3.]] {
        let poles = [
            Point3::new(-1., 0., 0.),
            Point3::new(0., 1., 0.),
            Point3::new(1., 0., 0.),
        ];
        let (curve, target, p, residual) = invert_quadratic_point(knots, poles, 0.);
        println!(
            "knots{:?}, exact start{target:?}: inverse{p}, residual{residual}",
            curve.knots(),
        );
        assert!(residual < 1e-14);
    }
}

#[test]
fn numerical_0922b_small_domain_inverse() {
    for d in [1., 1e-16] {
        let poles = [
            Point3::new(0.1875, 0., 0.),
            Point3::new(-0.3125, 0.05, 0.),
            Point3::new(0.1875, 0.1, 0.),
        ];
        let (_, target, p, residual) =
            invert_quadratic_point(vec![0., 0., 0., d, d, d], poles, 0.75 * d);
        println!(
            "d{d:e},target{target:?}:inverse{},residual{residual}",
            p / d
        );
        assert!(residual < 1e-14);
    }
}

#[test]
fn numerical_0922b_discontinuous_curve_inverse() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let curve = NurbsCurve::from_lanes(
            2,
            vec![0., 0., 0., 0.5, 0.5, 0.5, 1., 1., 1.],
            vec![0., 1., 2., 10., 11., 12.]
                .into_iter()
                .map(|x| Point3::new(x, 0., 0.))
                .collect(),
            None,
            false,
        )
        .unwrap();
        let target = Point3::new(11., 0., 0.);
        let p = closest_nurbs_curve_parameter_with_budget(
            &curve,
            target,
            None,
            &GeometryWorkBudget::from_context(geometry_ctx, 100_000),
        )
        .unwrap();
        let actual = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve,
            p,
        )
        .unwrap();
        println!("discontinuous quadratic target11: parameter{p}, actual{actual:?}");
        assert!(actual.distance(target) < 1e-14);
    });
}
#[test]
fn numerical_audit_pcurve_newton_converges_on_small_chart() {
    for d in [1., 1e-16] {
        let p = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                2,
                vec![0., 0., 0., d, d, d],
                vec![
                    Point2::new(0., 0.),
                    Point2::new(0., 0.),
                    Point2::new(1., 0.),
                ],
                None,
                false,
            )
            .unwrap(),
        };
        let t = closest_pcurve_parameter_from_seed(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &p,
            Point2::new(0.25, 0.),
            0.9 * d,
        )
        .expect("evaluation stays within session limits")
        .unwrap();
        assert!(
            (cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &p,
                t
            )
            .unwrap()
            .u - 0.25)
                .abs()
                < 64. * f64::EPSILON
        );
    }
}
#[test]
fn numerical_audit_inverse_and_grid_keep_wide_finite_chart() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        for [a, b] in [[0., 1.], [-1e308, 1e308]] {
            let curve = NurbsCurve::from_lanes(
                1,
                vec![a, a, b, b],
                vec![Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)],
                None,
                false,
            )
            .unwrap();
            let t = closest_nurbs_curve_parameter_with_budget(
                &curve,
                Point3::new(0.3, 0., 0.),
                None,
                &GeometryWorkBudget::from_context(geometry_ctx, 100_000),
            )
            .unwrap();
            assert!(
                (cadmpeg_ir::eval::decode::nurbs_curve_point_at(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &curve,
                    t
                )
                .unwrap()
                .x - 0.3)
                    .abs()
                    < 64. * f64::EPSILON
            );
            let p = PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![a, a, b, b],
                    vec![Point2::new(0., 0.), Point2::new(1., 0.)],
                    None,
                    false,
                )
                .unwrap(),
            };
            let t = closest_pcurve_parameter_from_coarse_grid(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &p,
                Point2::new(0.3, 0.),
            )
            .expect("evaluation stays within session limits")
            .unwrap();
            assert!(
                (cadmpeg_ir::eval::decode::pcurve_uv(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &p,
                    t
                )
                .unwrap()
                .u - 0.3)
                    .abs()
                    < 64. * f64::EPSILON
            );
        }
        assert_eq!(scalar_bezier_value(&[0., 1.], 0., [-1e308, 1e308]), 0.5);
        assert_eq!(
            homogeneous_residual_distance(&[[-0.5, 0., 1.], [0.5, 0., 1.]], 0., [-1e308, 1e308]),
            0.
        );
    });
}

fn overflowing_plane_model() -> (cadmpeg_ir::CadIr, SurfaceId, SurfaceGeometry) {
    let surface_id = SurfaceId::mint("test:nx:surface#overflow").expect("identity grammar");
    let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("valid PlaneSurface fixture"),
    ));
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            surface_id.clone(),
            geometry.clone(),
        ));
    (ir, surface_id, geometry)
}

#[test]
fn a_decoded_surface_point_that_overflows_is_returned_without_a_fallback() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let (ir, surface_id, geometry) = overflowing_plane_model();
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        for point in [
            decoded_surface_point_inner_with_budget(&index, &surface_id, f64::MAX, 3.0, 0, &budget)
                .expect("evaluation stays within session limits"),
            decoded_surface_point_with_geometry_and_budget(
                &index,
                &surface_id,
                &geometry,
                f64::MAX,
                3.0,
                0,
                &budget,
            )
            .expect("evaluation stays within session limits"),
        ] {
            assert!(
                point.is_some_and(|point| point.x.is_nan() && point.y == 3.0 && point.z == 0.0),
                "{point:?}"
            );
        }
    });
}

#[test]
fn a_decoded_placed_surface_point_that_overflows_is_returned_without_a_fallback() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let surface_id =
            SurfaceId::mint("test:nx:surface#placed-overflow").expect("identity grammar");
        let geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Plane(
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(0.0, 0.0, 1.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .expect("valid PlaneSurface fixture"),
                )),
                cadmpeg_ir::transform::Transform::affine([
                    [1.0, 0.0, 0.0, f64::MAX],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("affine transform"),
            )
            .expect("valid PlacedSurface fixture"),
        ));
        let mut ir = cadmpeg_ir::CadIr::empty();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                surface_id.clone(),
                geometry.clone(),
            ));
        let index = cadmpeg_ir::index::ModelIndex::build(&ir);
        let budget = GeometryWorkBudget::from_context(geometry_ctx, 1024);
        for point in [
            decoded_surface_point_inner_with_budget(&index, &surface_id, f64::MAX, 3.0, 0, &budget)
                .expect("evaluation stays within session limits"),
            decoded_surface_point_with_geometry_and_budget(
                &index,
                &surface_id,
                &geometry,
                f64::MAX,
                3.0,
                0,
                &budget,
            )
            .expect("evaluation stays within session limits"),
        ] {
            assert_eq!(point, Some(Point3::new(f64::INFINITY, 3.0, 0.0)));
        }
    });
}

#[test]
fn closest_pcurve_helpers_preserve_session_depth_refusal() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    let line = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
            None,
            false,
        )
        .expect("valid line"),
    };
    for coarse in [false, true] {
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("empty root");
        let result = if coarse {
            closest_pcurve_parameter_from_coarse_grid(&ctx, &line, Point2::new(0.5, 0.0))
        } else {
            closest_pcurve_parameter_from_seed(&ctx, &line, Point2::new(0.5, 0.0), 0.2)
        };
        let limit = result.expect_err("first evaluator frame refuses");
        assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
        assert_eq!((limit.limit, limit.used, limit.additional), (0, 0, 1));
        assert_eq!(ctx.resource_refusal(), Some(limit));
        assert_eq!(
            closest_pcurve_parameter_from_coarse_grid(&ctx, &line, Point2::new(0.5, 0.0)),
            Err(limit)
        );
        assert_eq!(
            closest_pcurve_parameter_from_seed(&ctx, &line, Point2::new(0.5, 0.0), 0.2),
            Err(limit)
        );
    }
}

#[test]
fn closest_contact_pcurve_damps_overshooting_newton_step() {
    crate::test_support::with_decode_context(|geometry_ctx| {
        let mut ir = cadmpeg_ir::CadIr::empty();
        let id = SurfaceId::mint("nx:test:surface#plane-damped").unwrap();
        ir.geometry
            .surfaces
            .push(cadmpeg_ir::geometry::Surface::new(
                id.clone(),
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                            Point3::new(0.0, 0.0, 0.0),
                            Vector3::new(0.0, 0.0, 1.0),
                            Vector3::new(1.0, 0.0, 0.0),
                        )
                        .unwrap(),
                    ),
                ),
            ));
        let index = cadmpeg_ir::index::ModelIndex::new_model_only(&ir);
        // Exact parabola C(u) = (u, u^2) for u in [-1.0, 1.1].
        let parabola = PcurveGeometry::Nurbs {
            nurbs: PcurveNurbs::from_lanes(
                2,
                vec![-1.0, -1.0, -1.0, 1.1, 1.1, 1.1],
                vec![
                    Point2::new(-1.0, 1.0),
                    Point2::new(0.05, -1.1),
                    Point2::new(1.1, 1.21),
                ],
                None,
                false,
            )
            .unwrap(),
        };
        let t = closest_contact_pcurve_parameter_with_geometry_and_budget(
            &index,
            &id,
            &parabola,
            Point3::new(0.0, -5.0, 0.0),
            Some(0.05),
            &GeometryWorkBudget::from_context(geometry_ctx, 100_000),
        )
        .unwrap()
        .unwrap();
        assert!(
            t.abs() < 1.0e-9,
            "expected damped convergence to 0, got {t}"
        );
    });
}

#[test]
fn closest_pcurve_from_seed_damps_overshooting_step_and_converges() {
    // Exact parabola C(u) = (u, u^2) for u in [-1.0, 1.0]; target (0, -5) is on
    // the convex side so undamped Gauss-Newton diverges away from u = 0.
    let parabola = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            2,
            vec![-1.0, -1.0, -1.0, 1.0, 1.0, 1.0],
            vec![
                Point2::new(-1.0, 1.0),
                Point2::new(0.0, -1.0),
                Point2::new(1.0, 1.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };
    let t = closest_pcurve_parameter_from_seed(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &parabola,
        Point2::new(0.0, -5.0),
        0.1,
    )
    .unwrap()
    .unwrap();
    assert!(
        t.abs() < 1.0e-9,
        "expected damped convergence to 0, got {t}"
    );
}
