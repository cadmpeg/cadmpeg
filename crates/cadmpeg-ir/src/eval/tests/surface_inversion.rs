// SPDX-License-Identifier: Apache-2.0
//! Surface inversion regressions.

use super::bilinear_surface;
use super::nurbs_surface_parameter_and_point_near_point;
use super::nurbs_surface_parameter_within_tolerance;
use super::NurbsSurface;
use super::NurbsSurfaceAxis;
use super::NurbsSurfaceLanes;
use super::Point2;
use super::Point3;
use super::WorkBudget;

const EPS_INVERSE_CONTRACT_MARGIN: f64 = 1.0e-12;
const EPS_SURFACE_INVERSE_FIT: f64 = 1.0e-10;

#[test]
fn nurbs_surface_inverse_distinguishes_closest_and_tolerance_contracts() {
    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.2);
    let closest = crate::eval::nurbs_surface_closest_parameter_with_budget(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        &cadmpeg_core::decode::WorkBudget::new(crate::eval::DEFAULT_NURBS_SURFACE_INVERSION_WORK),
    )
    .expect("find the closest NURBS surface parameters")
    .expect("closest surface parameter");
    assert!((closest.u - 0.3).abs() < 1.0e-12);
    assert!((closest.v - 0.7).abs() < 1.0e-12);
    assert!(nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        0.19,
        None,
    )
    .expect("find the NURBS surface parameters within tolerance")
    .is_none());
    assert!(nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        0.2 + EPS_INVERSE_CONTRACT_MARGIN,
        None,
    )
    .expect("find the NURBS surface parameters within tolerance")
    .is_some());
}

#[test]
fn a_surface_inverse_keeps_searching_when_the_distance_gap_crosses_its_tolerance() {
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = NurbsSurface::from_lanes(
        axis(),
        axis(),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(2.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("skew bilinear patch");
    let point = Point3::new(1.5, 1.05, 0.0);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let fitting = nurbs_surface_parameter_within_tolerance(&ctx, &surface, point, None, 0.06, None)
        .expect("solve within tolerance")
        .expect("the point at u=0.5,v=1 is only 0.05 away");
    let mapped = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        fitting.u,
        fitting.v,
    )
    .expect("surface point");
    assert!(mapped.get().distance(point) <= 0.06);
    assert!(
        nurbs_surface_parameter_within_tolerance(&ctx, &surface, point, None, 0.04, None)
            .expect("solve below minimum distance")
            .is_none()
    );
}

#[test]
fn a_fit_below_the_numeric_floor_is_found_or_exhausts_its_work() {
    const FIT_TOLERANCE: f64 = 1.0e-30;
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("quadratic patch S(u,v)=(u squared,v,0)");
    let point = Point3::new(0.0, 0.5, 0.0);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let budget = WorkBudget::new(1 << 14);
    let result = nurbs_surface_parameter_within_tolerance(
        &ctx,
        &surface,
        point,
        None,
        FIT_TOLERANCE,
        Some(&budget),
    )
    .expect("fit search");
    if let Some(parameters) = result {
        let mapped = crate::eval::decode::nurbs_surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            parameters.u,
            parameters.v,
        )
        .expect("surface point");
        assert!(mapped.get().distance(point) <= FIT_TOLERANCE);
    } else {
        assert!(
            budget.exhausted(),
            "u=0,v=0.5 fits exactly; absence needs exhausted work"
        );
    }
}

#[test]
fn a_fit_search_splits_the_axis_that_still_has_representable_midpoints() {
    const FIT_TOLERANCE: f64 = 1.0e-30;
    for transpose in [false, true] {
        let wide = NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false);
        let high = 1.0_f64.next_up();
        let narrow = NurbsSurfaceAxis::new(1, vec![1.0, 1.0, high, high], false);
        let rows = vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        ];
        let (u, v, rows) = if transpose {
            let transposed = (0..2)
                .map(|column| rows.iter().map(|row| row[column]).collect())
                .collect();
            (narrow, wide, transposed)
        } else {
            (wide, narrow, rows)
        };
        let surface = NurbsSurface::from_lanes(u, v, NurbsSurfaceLanes::new(rows, None), false)
            .expect("patch with one indivisible parameter span");
        let point = Point3::new(0.0, 0.0, 0.0);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let parameters = nurbs_surface_parameter_within_tolerance(
            &ctx,
            &surface,
            point,
            None,
            FIT_TOLERANCE,
            None,
        )
        .expect("inverse")
        .expect("the lower corner fits and the quadratic axis can still be split");
        let mapped = crate::eval::decode::nurbs_surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            parameters.u,
            parameters.v,
        )
        .expect("surface point");
        assert!(mapped.get().distance(point) <= FIT_TOLERANCE);
    }
}

#[test]
fn a_fit_search_tests_the_corners_of_an_indivisible_patch() {
    const FIT_TOLERANCE: f64 = 1.0e-30;
    for scale in [1.0, 1.0e-15] {
        let high = 1.0_f64.next_up();
        let surface = NurbsSurface::from_lanes(
            NurbsSurfaceAxis::new(2, vec![1.0, 1.0, 1.0, high, high, high], false),
            NurbsSurfaceAxis::new(1, vec![1.0, 1.0, high, high], false),
            NurbsSurfaceLanes::new(
                vec![
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                    vec![Point3::new(scale, 0.0, 0.0), Point3::new(scale, 1.0, 0.0)],
                ],
                None,
            ),
            false,
        )
        .expect("patch with indivisible parameter spans");
        let point = Point3::new(scale, 0.0, 0.0);
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let parameters = nurbs_surface_parameter_within_tolerance(
            &ctx,
            &surface,
            point,
            None,
            FIT_TOLERANCE,
            None,
        )
        .expect("inverse")
        .expect("the upper u and lower v corner fits exactly");
        let mapped = crate::eval::decode::nurbs_surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            parameters.u,
            parameters.v,
        )
        .expect("surface point");
        assert!(mapped.get().distance(point) <= FIT_TOLERANCE);
    }
}

#[test]
fn rounded_patch_midpoints_keep_their_control_bounds() {
    const FIT_TOLERANCE: f64 = 1.0e-15;
    let root = 13.0_f64 / 23.0;
    let power = [
        root.powi(4),
        -4.0 * root.powi(3),
        6.0 * root.powi(2),
        -4.0 * root,
        1.0,
    ];
    let rows = (0..=4)
        .map(|i| {
            let x: f64 = (0..=i)
                .map(|k| {
                    power[k] * crate::geometry::nurbs::bezier::binomial(i, k).unwrap()
                        / crate::geometry::nurbs::bezier::binomial(4, k).unwrap()
                })
                .sum();
            vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 1.0, 0.0)]
        })
        .collect();
    let high = 1.0 + 23.0 * f64::EPSILON;
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(
            4,
            vec![1.0, 1.0, 1.0, 1.0, 1.0, high, high, high, high, high],
            false,
        ),
        NurbsSurfaceAxis::new(
            1,
            vec![1.0, 1.0, 1.0_f64.next_up(), 1.0_f64.next_up()],
            false,
        ),
        NurbsSurfaceLanes::new(rows, None),
        false,
    )
    .expect("quartic strip on a short parameter domain");
    let point = Point3::new(0.0, 0.0, 0.0);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let known = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        1.0 + 13.0 * f64::EPSILON,
        1.0,
    )
    .expect("known representable fit");
    assert!(known.get().distance(point) <= FIT_TOLERANCE);
    let parameters =
        nurbs_surface_parameter_within_tolerance(&ctx, &surface, point, None, FIT_TOLERANCE, None)
            .expect("inverse")
            .expect("the quartic has a fitting representable root");
    let mapped = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        parameters.u,
        parameters.v,
    )
    .expect("surface point");
    assert!(mapped.get().distance(point) <= FIT_TOLERANCE);
}

#[test]
fn nurbs_surface_inverse_admits_its_tolerance_before_the_search() {
    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.2);
    let budget = || WorkBudget::new(crate::eval::DEFAULT_NURBS_SURFACE_INVERSION_WORK);
    for tolerance in [-1.0e-12, f64::NAN, f64::INFINITY] {
        assert!(nurbs_surface_parameter_within_tolerance(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &surface,
            point,
            None,
            tolerance,
            Some(&budget()),
        )
        .expect("find the NURBS surface parameters within tolerance")
        .is_none());
    }
    let tolerance = crate::scalar::NonNegativeReal::new(0.2 + 1.0e-12).unwrap();
    let parameters = crate::eval::nurbs_surface_parameter_within_nonnegative_tolerance_with_budget(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        tolerance,
        &budget(),
    )
    .expect("compute the NURBS surface parameter within nonnegative tolerance");
    assert!(parameters.is_some());
    assert_eq!(
        parameters,
        nurbs_surface_parameter_within_tolerance(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &surface,
            point,
            None,
            tolerance.get(),
            Some(&budget()),
        )
        .expect("find the NURBS surface parameters within tolerance")
    );
}

#[test]
fn budgeted_nurbs_surface_inverse_stops_before_unbounded_patch_work() {
    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.0);
    let budget = WorkBudget::new(0);

    assert!(nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        EPS_SURFACE_INVERSE_FIT,
        Some(&budget),
    )
    .expect("find the NURBS surface parameters within tolerance")
    .is_none());
    assert!(budget.exhausted());

    let budget = WorkBudget::new(10_000);
    let parameters = nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        None,
        EPS_SURFACE_INVERSE_FIT,
        Some(&budget),
    )
    .expect("find the NURBS surface parameters within tolerance")
    .expect("a valid surface fits within a larger caller-owned budget");
    assert!((parameters.u - 0.3).abs() < 1.0e-12);
    assert!((parameters.v - 0.7).abs() < 1.0e-12);
    assert!(budget.consumed() > 0);
}

#[test]
fn a_fit_on_a_large_surface_costs_the_work_of_the_spans_near_the_point() {
    const POLES: u16 = 200;
    const SPANS: usize = 197 * 197;
    let axis = || {
        let inner = (0..=197_u16).map(f64::from);
        let knots = [0.0; 3].into_iter().chain(inner).chain([197.0; 3]);
        NurbsSurfaceAxis::new(3, knots.collect::<Vec<_>>(), false)
    };
    let poles = (0..POLES)
        .map(|u| {
            (0..POLES)
                .map(|v| {
                    let (x, y) = (f64::from(u), f64::from(v));
                    Point3::new(x, y, (0.1 * x).sin() * (0.07 * y).cos())
                })
                .collect()
        })
        .collect();
    let surface =
        NurbsSurface::from_lanes(axis(), axis(), NurbsSurfaceLanes::new(poles, None), false)
            .expect("large sheet");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let on = crate::eval::decode::nurbs_surface_point(&ctx, &surface, 101.3, 57.8)
        .expect("surface point")
        .get();
    let search = |point| {
        let budget = WorkBudget::new(SPANS);
        let found = nurbs_surface_parameter_within_tolerance(
            &ctx,
            &surface,
            point,
            None,
            1.0e-6,
            Some(&budget),
        )
        .expect("fit search");
        assert!(!budget.exhausted());
        found
    };
    let found = search(on).expect("a point on the sheet");
    let found = Point2::new(found.u, found.v);
    assert!((found.u - 101.3).abs() < 1.0e-6 && (found.v - 57.8).abs() < 1.0e-6);
    assert!(search(Point3::new(on.x, on.y, on.z + 0.1)).is_none());
}

#[track_caller]
fn assert_seeded_search_exhausts(
    surface: &NurbsSurface,
    point: Point3,
    seed: Point2,
    fit_tolerance: f64,
    cap: usize,
) {
    let exhausted_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let exhausted_budget = WorkBudget::new(cap);
    let exhausted = nurbs_surface_parameter_within_tolerance(
        &exhausted_ctx,
        surface,
        point,
        Some(seed),
        fit_tolerance,
        Some(&exhausted_budget),
    );
    assert_eq!(exhausted, Ok(None));
    assert!(exhausted_budget.exhausted());
    assert_eq!(
        crate::eval::admission::EvaluationAdmission::Decode(&exhausted_ctx)
            .within_work_slice(&exhausted_budget, |admission| {
                crate::eval::decode::nurbs_surface_point(admission, surface, 0.3, 0.7)
            }),
        Err(crate::eval::EvaluationFailure::WorkExhausted)
    );
    assert_eq!(exhausted_ctx.resource_refusal(), None);
    assert!(exhausted_ctx.finish_session().is_ok());
}

#[test]
fn budgeted_nurbs_surface_inverse_accepts_a_fit_qualified_seed_first() {
    const FIT_TOLERANCE: f64 = 1.0e-12;

    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.0);
    assert_seeded_search_exhausts(&surface, point, Point2::new(0.3, 0.7), FIT_TOLERANCE, 12);
    let budget = WorkBudget::new(20);
    let parameters = nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        Some(Point2::new(0.3, 0.7)),
        FIT_TOLERANCE,
        Some(&budget),
    )
    .expect("find the NURBS surface parameters within tolerance")
    .expect("a fit-qualified continuation seed does not need global search");

    assert_eq!(parameters, Point2::new(0.3, 0.7));
    assert_eq!(budget.consumed(), 4 * 5);
}

#[test]
fn budgeted_nurbs_surface_inverse_refines_an_approximate_seed_before_global_search() {
    const FIT_TOLERANCE: f64 = 1.0e-10;
    const PARAMETER_TOLERANCE: f64 = 1.0e-12;

    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.0);
    assert_seeded_search_exhausts(&surface, point, Point2::new(0.29, 0.69), FIT_TOLERANCE, 64);
    let budget = WorkBudget::new(32768);
    let parameters = nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point,
        Some(Point2::new(0.29, 0.69)),
        FIT_TOLERANCE,
        Some(&budget),
    )
    .expect("find the NURBS surface parameters within tolerance")
    .expect("a nearby seed should be refined before global patch search");

    assert!((parameters.u - 0.3).abs() <= PARAMETER_TOLERANCE);
    assert!((parameters.v - 0.7).abs() <= PARAMETER_TOLERANCE);
    assert!(budget.consumed() > 0);
}

#[test]
fn nurbs_surface_local_inverse_returns_a_forward_checked_candidate() {
    let surface = bilinear_surface();
    let point = Point3::new(0.3, 0.7, 0.2);
    let parameters = nurbs_surface_parameter_and_point_near_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        point,
        None,
    )
    .map(|found| found.map(|(uv, _)| uv))
    .expect("compute the NURBS surface parameter near point")
    .expect("bounded local surface candidate");
    let mapped = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        parameters.u,
        parameters.v,
    )
    .expect("surface point");
    assert!(mapped.distance(point) <= 0.2 + f64::EPSILON * 1024.0);
    assert!((parameters.u - 0.3).abs() < f64::EPSILON * 1024.0);
    assert!((parameters.v - 0.7).abs() < f64::EPSILON * 1024.0);
}

#[test]
fn nurbs_surface_inverse_handles_rational_internal_spans() {
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.5, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(0.5, 0.0, 0.2), Point3::new(0.5, 1.0, 0.2)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            Some(vec![1.0, 1.0, 0.7, 0.7, 1.0, 1.0])
                .map(|values| values.chunks(2_usize).map(<[_]>::to_vec).collect()),
        ),
        false,
    )
    .unwrap();
    let point = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        0.75,
        0.4,
    )
    .expect("surface point");
    let parameters = nurbs_surface_parameter_within_tolerance(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surface,
        point.get(),
        None,
        EPS_SURFACE_INVERSE_FIT,
        None,
    )
    .expect("find the NURBS surface parameters within tolerance")
    .expect("rational multi-span inverse");
    assert!((parameters.u - 0.75).abs() < 1.0e-9);
    assert!((parameters.v - 0.4).abs() < 1.0e-9);
}

#[test]
fn nurbs_surface_local_inverse_answers_alike_whether_or_not_it_is_charged() {
    let surface = quarter_cylinder();
    let mut consumed = 0;
    for angle in 0..=8 {
        let angle = f64::from(angle) * std::f64::consts::FRAC_PI_2 / 8.0;
        for radius in [0.5, 1.9, 2.0, 2.3, 4.0] {
            for height in [-1.0, 0.4, 2.9, 4.5] {
                let point = Point3::new(radius * angle.cos(), radius * angle.sin(), height);
                for seed in [
                    None,
                    Some(Point2::new(0.9, 0.1)),
                    Some(Point2::new(0.2, 0.6)),
                ] {
                    let unsliced = nurbs_surface_parameter_and_point_near_point(
                        crate::eval::admission::EvaluationAdmission::Standard,
                        &surface,
                        point,
                        seed,
                    )
                    .map(|found| found.map(|(uv, _)| uv))
                    .expect("an unsliced inverse is not refused");
                    let budget = WorkBudget::new(1 << 40);
                    let sliced = crate::eval::admission::EvaluationAdmission::Standard
                        .within_work_slice(&budget, |admission| {
                            Ok::<_, crate::eval::EvaluationFailure<()>>(
                                nurbs_surface_parameter_and_point_near_point(
                                    admission, &surface, point, seed,
                                )
                                .map(|found| found.map(|(uv, _)| uv)),
                            )
                        })
                        .expect("an ample slice is not exhausted")
                        .expect("a sliced inverse is not refused");
                    consumed += budget.consumed();
                    let bits = |parameters: Option<crate::scalar::FinitePoint2>| {
                        parameters
                            .map(|parameters| [parameters.u.to_bits(), parameters.v.to_bits()])
                    };
                    assert_eq!(bits(unsliced), bits(sliced), "{point:?} from {seed:?}");
                }
            }
        }
    }
    assert!(consumed > 0);
}

fn sliced_inversion(
    budget: usize,
    each_step: bool,
    run: &dyn Fn(&cadmpeg_core::decode::DecodeContext<'_>, &WorkBudget) -> String,
) -> (String, Option<usize>) {
    super::CHARGE_EACH_STEP.set(each_step);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let parent = WorkBudget::new(budget);
    let answer = run(&ctx, &parent);
    super::CHARGE_EACH_STEP.set(false);
    let finished = ctx.finish_session().is_ok();
    (
        format!("{answer} {finished}"),
        (!parent.exhausted()).then(|| parent.remaining()),
    )
}

#[test]
fn surface_inversion_with_its_point_answers_as_inversion_then_evaluation() {
    let standard = || crate::eval::admission::EvaluationAdmission::Standard;
    for surface in [quarter_cylinder(), cubic_patch()] {
        for point in [Point3::new(1.3, 1.1, 0.7), Point3::new(2.5, 0.4, 2.0)] {
            for seed in [None, Some(Point2::new(0.9, 0.1))] {
                let parameters =
                    nurbs_surface_parameter_and_point_near_point(standard(), &surface, point, seed)
                        .map(|found| found.map(|(uv, _)| uv))
                        .expect("an unlimited inversion")
                        .expect("a candidate");
                let (with_point, position) =
                    crate::eval::nurbs_surface_parameter_and_point_near_point(
                        standard(),
                        &surface,
                        point,
                        seed,
                    )
                    .expect("an unlimited inversion")
                    .expect("a candidate");
                let evaluated = crate::eval::decode::nurbs_surface_point(
                    standard(),
                    &surface,
                    parameters.u,
                    parameters.v,
                )
                .expect("surface point");
                assert_eq!(with_point, parameters);
                assert_eq!(position, evaluated);
            }
        }
    }
}

fn answers_and_charges_as_each_step(
    run: &dyn Fn(&cadmpeg_core::decode::DecodeContext<'_>, &WorkBudget) -> String,
) -> usize {
    let unlimited = 1 << 40;
    let (_, remaining) = sliced_inversion(unlimited, true, run);
    let charged = unlimited - remaining.expect("an unlimited budget remains");
    let stride = (charged / 400).max(1);
    for budget in (0..=charged + 1)
        .step_by(stride)
        .chain([charged, unlimited])
    {
        assert_eq!(
            sliced_inversion(budget, false, run),
            sliced_inversion(budget, true, run),
            "budget {budget} of {charged}"
        );
    }
    charged
}

fn quarter_cylinder() -> NurbsSurface {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 3.0)],
                vec![Point3::new(2.0, 2.0, 0.0), Point3::new(2.0, 2.0, 3.0)],
                vec![Point3::new(0.0, 2.0, 0.0), Point3::new(0.0, 2.0, 3.0)],
            ],
            Some(vec![vec![1.0, 1.0], vec![half, half], vec![1.0, 1.0]]),
        ),
        false,
    )
    .unwrap()
}

fn cubic_patch() -> NurbsSurface {
    let axis =
        || NurbsSurfaceAxis::new(3, vec![0.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0, 1.0], false);
    let rows = (0..5)
        .map(|i| {
            (0..5)
                .map(|j| {
                    let (x, y) = (f64::from(i), f64::from(j));
                    Point3::new(x, y, 0.1 * x * y - 0.2 * x + 0.3 * y * y)
                })
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(axis(), axis(), NurbsSurfaceLanes::new(rows, None), false).unwrap()
}

#[test]
fn surface_inversions_that_pay_their_work_at_once_answer_and_charge_as_each_step() {
    let mut charged = 0;
    for surface in [quarter_cylinder(), cubic_patch()] {
        let on_surface = crate::eval::decode::nurbs_surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            0.37,
            0.61,
        )
        .expect("surface point")
        .get();
        for point in [
            on_surface,
            Point3::new(1.3, 1.1, 0.7),
            Point3::new(2.5, 0.4, 2.0),
        ] {
            for seed in [
                None,
                Some(Point2::new(0.9, 0.1)),
                Some(Point2::new(0.37, 0.61)),
            ] {
                charged += answers_and_charges_as_each_step(&|ctx, budget| {
                    let answer = crate::eval::admission::EvaluationAdmission::Decode(ctx)
                        .within_work_slice(budget, |admission| {
                            crate::eval::nurbs_surface_parameter_fit_near_point(
                                admission,
                                &surface,
                                point,
                                seed,
                                EPS_SURFACE_INVERSE_FIT,
                            )
                        });
                    format!("{answer:?}")
                });
                charged += answers_and_charges_as_each_step(&|ctx, budget| {
                    let answer = crate::eval::admission::EvaluationAdmission::Decode(ctx)
                        .within_work_slice(budget, |admission| {
                            Ok::<_, crate::eval::EvaluationFailure<()>>(
                                nurbs_surface_parameter_and_point_near_point(
                                    admission, &surface, point, seed,
                                )
                                .map(|found| found.map(|(uv, _)| uv)),
                            )
                        });
                    format!("{answer:?}")
                });
                charged += answers_and_charges_as_each_step(&|ctx, budget| {
                    let answer = crate::eval::admission::EvaluationAdmission::Decode(ctx)
                        .within_work_slice(budget, |admission| {
                            Ok::<_, crate::eval::EvaluationFailure<()>>(
                                crate::eval::nurbs_surface_parameter_and_point_near_point(
                                    admission, &surface, point, seed,
                                ),
                            )
                        });
                    format!("{answer:?}")
                });
                charged += answers_and_charges_as_each_step(&|ctx, budget| {
                    let answer = nurbs_surface_parameter_within_tolerance(
                        ctx,
                        &surface,
                        point,
                        seed,
                        EPS_SURFACE_INVERSE_FIT,
                        Some(budget),
                    );
                    format!("{answer:?}")
                });
            }
        }
    }
    assert!(charged > 0);
}

#[test]
fn a_search_from_no_seed_answers_alike_after_another_surface_takes_its_place() {
    let search = |surface: &NurbsSurface, point: Point3| {
        nurbs_surface_parameter_and_point_near_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            surface,
            point,
            None,
        )
        .map(|found| found.map(|(uv, _)| uv))
        .expect("an unsliced search is not refused")
        .map(|parameters| [parameters.u.to_bits(), parameters.v.to_bits()])
    };
    let alone = |surface: fn() -> NurbsSurface, point: Point3| {
        std::thread::scope(|scope| scope.spawn(|| search(&surface(), point)).join())
            .expect("search thread")
    };
    for point in [
        Point3::new(1.3, 1.1, 0.7),
        Point3::new(2.5, 0.4, 2.0),
        Point3::new(3.5, 0.5, 1.0),
    ] {
        let mut surface = quarter_cylinder();
        let first = search(&surface, point);
        surface = cubic_patch();
        let second = search(&surface, point);
        assert_eq!(first, alone(quarter_cylinder, point), "{point:?}");
        assert_eq!(second, alone(cubic_patch, point), "{point:?}");
    }
}

#[test]
fn a_search_from_no_seed_charges_alike_whether_or_not_its_thread_has_the_grid() {
    let search = |surface: &NurbsSurface, point: Point3, budget: usize| {
        sliced_inversion(budget, false, &|ctx, budget| {
            let answer = crate::eval::admission::EvaluationAdmission::Decode(ctx)
                .within_work_slice(budget, |admission| {
                    Ok::<_, crate::eval::EvaluationFailure<()>>(
                        nurbs_surface_parameter_and_point_near_point(
                            admission, surface, point, None,
                        )
                        .map(|found| found.map(|(uv, _)| uv)),
                    )
                });
            format!("{answer:?}")
        })
    };
    let unlimited = 1 << 40;
    for surface in [quarter_cylinder(), cubic_patch()] {
        for point in [Point3::new(1.3, 1.1, 0.7), Point3::new(2.5, 0.4, 2.0)] {
            let (_, remaining) = search(&surface, point, unlimited);
            let charged = unlimited - remaining.expect("an unlimited budget remains");
            for budget in [charged / 2, charged - 1, charged, unlimited] {
                let alone = std::thread::scope(|scope| {
                    scope.spawn(|| search(&surface, point, budget)).join()
                })
                .expect("search thread");
                assert_eq!(
                    search(&surface, point, budget),
                    alone,
                    "{budget} of {charged}"
                );
            }
        }
    }
}

fn rational_quartic_patch() -> NurbsSurface {
    let u_axis = NurbsSurfaceAxis::new(
        4,
        vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.3, 0.3, 1.0, 1.0, 1.0, 1.0, 1.0],
        false,
    );
    let v_axis = NurbsSurfaceAxis::new(
        3,
        vec![-1.0, -1.0, -1.0, -1.0, 0.25, 2.0, 2.0, 2.0, 2.0],
        false,
    );
    let rows = (0..7)
        .map(|i| {
            (0..5)
                .map(|j| {
                    let (x, y) = (f64::from(i), f64::from(j));
                    Point3::new(100.0 + x, -y, 0.5 * x * y - 0.25 * y * y + 3.0)
                })
                .collect()
        })
        .collect();
    let weights = (0..7)
        .map(|i| {
            (0..5)
                .map(|j| 1.0 + f64::from((i * 3 + j) % 4) / 8.0)
                .collect()
        })
        .collect();
    NurbsSurface::from_lanes(
        u_axis,
        v_axis,
        NurbsSurfaceLanes::new(rows, Some(weights)),
        false,
    )
    .unwrap()
}

#[test]
fn surface_jets_that_pay_their_work_at_once_answer_and_charge_as_each_step() {
    let mut charged = 0;
    for surface in [quarter_cylinder(), cubic_patch(), rational_quartic_patch()] {
        let axis = |knots: &[f64]| {
            let (start, end) = (knots[0], knots[knots.len() - 1]);
            [0.0, 0.3, 0.5, 0.71, 1.0].map(|at| start + at * (end - start))
        };
        for u in axis(surface.u_knots()) {
            for v in axis(surface.v_knots()) {
                charged += answers_and_charges_as_each_step(&|ctx, budget| {
                    let answer = crate::eval::admission::EvaluationAdmission::Decode(ctx)
                        .within_work_slice(budget, |admission| {
                            crate::eval::nurbs_surface_second_partials(
                                admission, &surface, u, v, None,
                            )
                        });
                    format!("{answer:?}")
                });
            }
        }
    }
    assert!(charged > 0);
}

#[test]
fn periodic_nurbs_inversion_wraps_seed_across_the_seam() {
    use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, TAU};
    let q = FRAC_PI_2;
    let v_knots = vec![
        0.0,
        0.0,
        0.0,
        q,
        q,
        2.0 * q,
        2.0 * q,
        3.0 * q,
        3.0 * q,
        TAU,
        TAU,
        TAU,
    ];
    let w = FRAC_1_SQRT_2;
    let ring = [
        (10.0, 0.0, 1.0),
        (10.0, 10.0, w),
        (0.0, 10.0, 1.0),
        (-10.0, 10.0, w),
        (-10.0, 0.0, 1.0),
        (-10.0, -10.0, w),
        (0.0, -10.0, 1.0),
        (10.0, -10.0, w),
        (10.0, 0.0, 1.0),
    ];
    let rows = [0.0, 5.0]
        .into_iter()
        .map(|z| ring.iter().map(|&(x, y, _)| Point3::new(x, y, z)).collect())
        .collect();
    let weights = (0..2)
        .map(|_| ring.iter().map(|&(_, _, wt)| wt).collect())
        .collect();
    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(2, v_knots, true),
        NurbsSurfaceLanes::new(rows, Some(weights)),
        false,
    )
    .unwrap();
    let admission = crate::eval::admission::EvaluationAdmission::Standard;
    let target = crate::eval::decode::nurbs_surface_point(admission, &surface, 0.5, TAU - 0.1)
        .unwrap()
        .get();
    let solved = crate::eval::nurbs_surface_parameter_and_point_near_point(
        admission,
        &surface,
        target,
        Some(crate::math::Point2::new(0.5, 0.05)),
    )
    .map(|found| found.map(|(uv, _)| uv))
    .unwrap()
    .expect("wraps across v seam");
    let image = crate::eval::decode::nurbs_surface_point(
        admission,
        &surface,
        solved.get().u,
        solved.get().v,
    )
    .unwrap()
    .get();
    assert!(
        image.distance(target) < 1.0e-9,
        "solved={:?} image={image:?} target={target:?}",
        solved.get()
    );
    assert!(
        solved.get().v > std::f64::consts::PI,
        "expected wrapped v near TAU - 0.1, got {}",
        solved.get().v
    );
}

#[test]
fn a_tilted_patch_clears_a_point_whose_nearest_parameters_run_out_of_work() {
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = NurbsSurface::from_lanes(
        axis(),
        axis(),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.5)],
                vec![Point3::new(1.0, 0.0, 1.0), Point3::new(1.0, 1.0, 1.5)],
            ],
            None,
        ),
        false,
    )
    .expect("tilted bilinear patch");
    let point = Point3::new(
        0.3 - 0.01 * 2.0 / 3.0,
        0.7 - 0.01 / 3.0,
        0.65 + 0.01 * 2.0 / 3.0,
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let work = || WorkBudget::new(100_000);
    let nearest = crate::eval::nurbs_surface_closest_parameter_with_budget(
        &ctx,
        &surface,
        point,
        None,
        &work(),
    )
    .expect("search the nearest parameters")
    .expect("separating plane bound solves the tilted patch within budget");
    assert!((nearest.u - 0.3).abs() < 1.0e-6, "got u={}", nearest.u);
    assert!((nearest.v - 0.7).abs() < 1.0e-6, "got v={}", nearest.v);
    let clears = |point, radius| {
        crate::eval::surface_clearance::nurbs_surface_clears_point_with_budget(
            &surface,
            point,
            radius,
            &work(),
        )
    };
    assert_eq!(clears(point, 0.005), Some(true));
    assert_eq!(clears(point, 0.02), Some(false));
    assert_eq!(clears(Point3::new(0.3, 0.7, 0.65), 0.005), Some(false));
    assert_eq!(clears(Point3::new(5.0, 5.0, 5.0), 1.0), Some(true));
    assert_eq!(
        crate::eval::surface_clearance::nurbs_surface_clears_point_with_budget(
            &surface,
            point,
            0.005,
            &WorkBudget::new(3),
        ),
        None
    );
}

#[test]
fn a_point_in_the_middle_of_a_max_width_surface_has_parameters() {
    let half = f64::MAX / 2.0;
    let axis = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = NurbsSurface::from_lanes(
        axis.clone(),
        axis,
        NurbsSurfaceLanes::new(
            vec![
                vec![
                    Point3::new(-half, -half, 0.0),
                    Point3::new(-half, half, 0.0),
                ],
                vec![Point3::new(half, -half, 0.0), Point3::new(half, half, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("max-width surface");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let nearest = crate::eval::nurbs_surface_closest_parameter_with_budget(
        &ctx,
        &surface,
        Point3::new(0.0, 0.0, 0.0),
        None,
        &WorkBudget::new(100_000),
    )
    .expect("no resource limit")
    .expect("closest parameter exists for max-width surface");
    assert!((nearest.u - 0.5).abs() < 1.0e-9, "u={}", nearest.u);
    assert!((nearest.v - 0.5).abs() < 1.0e-9, "v={}", nearest.v);
}

#[test]
fn a_max_width_plane_finds_a_third_point_with_and_without_a_seed() {
    let max = f64::MAX;
    let axis = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = NurbsSurface::from_lanes(
        axis.clone(),
        axis,
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(-max, -max, 0.0), Point3::new(-max, max, 0.0)],
                vec![Point3::new(max, -max, 0.0), Point3::new(max, max, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("full-range max-width plane");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let target = Point3::new(-max / 3.0, -max / 3.0, 0.0);
    for seed in [None, Some(Point2::new(0.5, 0.5))] {
        let (uv, _) = crate::eval::near_point::nurbs_surface_parameter_and_point_near_point(
            crate::eval::admission::EvaluationAdmission::Decode(&ctx),
            &surface,
            target,
            seed,
            None,
        )
        .expect("no resource limit")
        .expect("max-width plane finds a third point");
        assert!(
            (uv.u - 1.0 / 3.0).abs() < 1.0e-9 && (uv.v - 1.0 / 3.0).abs() < 1.0e-9,
            "seed={seed:?} uv={uv:?}"
        );
    }
}

#[test]
fn a_restart_that_runs_out_of_work_keeps_the_initial_foot() {
    let u_count = 33usize;
    let mut u_knots = vec![0.0; 4];
    for i in 1..=(u_count - 4) {
        u_knots.push(
            f64::from(u32::try_from(i).unwrap()) / f64::from(u32::try_from(u_count - 3).unwrap()),
        );
    }
    u_knots.extend([1.0; 4]);
    let u_axis = NurbsSurfaceAxis::new(3, u_knots, false);
    let v_axis = NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let denom = f64::from(u32::try_from(u_count - 1).unwrap());
    let rows: Vec<Vec<Point3>> = (0..u_count)
        .map(|i| {
            let u = f64::from(u32::try_from(i).unwrap()) / denom;
            let x = 100.0 * u;
            let z = 20.0 * (std::f64::consts::TAU * 8.0 * u).sin();
            vec![Point3::new(x, -10.0, z), Point3::new(x, 10.0, z)]
        })
        .collect();
    let surface =
        NurbsSurface::from_lanes(u_axis, v_axis, NurbsSurfaceLanes::new(rows, None), false)
            .unwrap();
    let point = crate::eval::decode::nurbs_surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &surface,
        1.0 / 32.0,
        0.5,
    )
    .unwrap()
    .get();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let full = WorkBudget::new(100_000);
    let exact = crate::eval::nurbs_surface_closest_parameter_with_budget(
        &ctx, &surface, point, None, &full,
    )
    .unwrap()
    .expect("full budget solves the folded surface");
    let full_work = full.consumed();
    let tight = WorkBudget::new(full_work.checked_sub(1).expect("restart consumes work"));
    let found = crate::eval::nurbs_surface_closest_parameter_with_budget(
        &ctx, &surface, point, None, &tight,
    )
    .unwrap();
    assert!(
        found.is_some(),
        "tight budget {full_work}-1 (exact={exact:?}) must keep the initial foot instead of returning None"
    );
}
