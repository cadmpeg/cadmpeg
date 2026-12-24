use crate::math::portable::Portable;
use crate::test_support::edit;

use crate::examples::unit_cube;
use crate::geometry::sampled::PolylineSamples;
use crate::geometry::sampled::PolylineVertex;
use crate::geometry::CurveGeometry;
use crate::geometry::SolvedCurveGeometry;
use crate::geometry::SolvedSurfaceGeometry;
use crate::geometry::SurfaceGeometry;
use crate::math::Point3;
use crate::math::Vector3;
use crate::report::check::Check;
use crate::validate::validate_neutral;

#[test]
fn periodic_nurbs_parameters_preserve_phase_and_wrap_for_evaluation() {
    let nurbs = crate::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 2.0, 2.0],
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ],
        None,
        true,
    )
    .unwrap();
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs.clone()));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            0.5
        ),
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            2.5
        )
    );

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let curve_id = ir.geometry.edges[0].curve().cloned().unwrap();
    ir.geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry = geometry;
    ir.geometry.edges[0].carrier =
        crate::topology::EdgeCarrier::new(ir.geometry.edges[0].curve().cloned(), Some([0.5, 2.5]))
            .unwrap();
    assert!(!validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));

    ir.geometry.edges[0].carrier = crate::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([0.5, 2.500_001]),
    )
    .unwrap();
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));

    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) = &mut ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .unwrap()
        .geometry
    else {
        panic!("unexpected branch")
    };
    {
        let replacement = false;
        edit::replace(nurbs, |previous| {
            crate::geometry::nurbs::NurbsCurve::new(
                previous.degree(),
                previous.knots().to_vec(),
                previous.pole_rows().clone(),
                replacement,
            )
        })
        .unwrap();
    };
    ir.geometry.edges[0].carrier =
        crate::topology::EdgeCarrier::new(ir.geometry.edges[0].curve().cloned(), Some([0.5, 2.5]))
            .unwrap();
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ParameterDomain));
}

#[test]
fn rational_quadratic_arc_evaluates_on_the_circle() {
    // Quarter circle of radius 5 as a rational quadratic Bezier.
    let weight = 0.5_f64.sqrt();
    let curve = crate::geometry::nurbs::NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(5.0, 0.0, 0.0),
            Point3::new(5.0, 5.0, 0.0),
            Point3::new(0.0, 5.0, 0.0),
        ],
        Some(vec![1.0, weight, 1.0]),
        false,
    )
    .unwrap();
    let point = crate::eval::decode::nurbs_curve_point_at(
        crate::eval::admission::EvaluationAdmission::Standard,
        &curve,
        0.5,
    )
    .unwrap();
    let radius = (point.x * point.x + point.y * point.y).sqrt();
    assert!((radius - 5.0).abs() < 1.0e-12, "mid-span radius {radius}");
}

#[test]
fn point_evaluation_borrows_only_indexed_nurbs_and_polyline_rows() {
    let curve = crate::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        Some(vec![1.0, 2.0]),
        false,
    )
    .unwrap();
    assert_eq!(
        curve
            .pole_rows()
            .point_at(1)
            .map(crate::units::FinitePoint3::get),
        Some(Point3::new(2.0, 0.0, 0.0))
    );
    assert_eq!(curve.pole_rows().weight_at(1), Some(2.0));
    assert!(curve.pole_rows().point_at(2).is_none());
    assert_eq!(
        crate::eval::decode::nurbs_curve_point_at(
            crate::eval::admission::EvaluationAdmission::Standard,
            &curve,
            0.5
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(4.0 / 3.0, 0.0, 0.0))
    );

    let polyline = crate::geometry::sampled::PolylineCurve::new(
        PolylineSamples::Unparameterized {
            points: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)]
                .try_into()
                .unwrap(),
        },
        0.01,
    )
    .unwrap();
    assert_eq!(
        polyline.point_at(1).map(crate::units::FinitePoint3::get),
        Some(Point3::new(2.0, 0.0, 0.0))
    );
    assert_eq!(
        polyline.parameter_at(1).map(crate::scalar::FiniteReal::get),
        Some(1.0)
    );
    assert!(polyline.point_at(2).is_none());
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            0.5
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(1.0, 0.0, 0.0))
    );
}

#[test]
fn rational_pcurve_membership_finds_interior_points_without_sampling() {
    use crate::math::Point2;

    let weight = 0.5_f64.sqrt();
    let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let controls = [
        Point2::new(5.0, 0.0),
        Point2::new(5.0, 5.0),
        Point2::new(0.0, 5.0),
    ];
    let weights = [1.0, weight, 1.0];
    let interior = crate::eval::nurbs_pcurve_uv(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        2,
        &knots,
        &controls,
        Some(&weights),
        0.375,
    )
    .unwrap();
    assert_eq!(
        crate::eval::nurbs_pcurve_contains_point(
            2,
            &knots,
            &controls,
            Some(&weights),
            *interior.as_raw(),
            1.0e-9,
        ),
        Some(true)
    );
    assert_eq!(
        crate::eval::nurbs_pcurve_contains_point(
            2,
            &knots,
            &controls,
            Some(&weights),
            Point2::new(4.0, 4.0),
            1.0e-6,
        ),
        Some(false)
    );
}

#[test]
fn analytic_parabola_and_hyperbola_use_step_parameterization() {
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let major = Vector3::new(1.0, 0.0, 0.0);
    let parabola = CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
        crate::geometry::analytic::ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            axis,
            major,
            2.0,
        )
        .unwrap(),
    ));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &parabola,
            1.5
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(4.5, 6.0, 0.0))
    );

    let hyperbola = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        crate::geometry::analytic::HyperbolaCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            axis,
            major,
            2.0,
            3.0,
        )
        .unwrap(),
    ));
    let point = crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.5,
    )
    .unwrap();
    assert_eq!(point.x, 1.0 + 2.0 * 0.5_f64.portable_cosh());
    assert_eq!(point.y, 2.0 + 3.0 * 0.5_f64.portable_sinh());
    assert_eq!(point.z, 3.0);
}

#[test]
fn transformed_carriers_preserve_basis_parameters() {
    let transform = crate::transform::Transform::affine([
        [-2.0, 0.0, 0.0, 4.0],
        [0.0, 2.0, 0.0, 5.0],
        [0.0, 0.0, 2.0, 6.0],
    ])
    .expect("affine transform");
    let curve = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        crate::geometry::PlacedCurve::try_new(
            Box::new(SolvedCurveGeometry::Line(
                crate::geometry::analytic::LineCurve::try_new(
                    Point3::new(1.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            transform,
        )
        .expect("placed curve"),
    ));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &curve,
            3.0
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(-4.0, 5.0, 6.0))
    );

    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        crate::geometry::PlacedSurface::try_new(
            Box::new(SolvedSurfaceGeometry::Plane(
                crate::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
            transform,
        )
        .expect("placed surface"),
    ));
    assert_eq!(
        crate::eval::decode::surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &surface,
            2.0,
            3.0
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.0, 11.0, 6.0))
    );
}

#[test]
fn polyline_carriers_evaluate_in_both_parameter_directions() {
    let increasing = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
        crate::geometry::sampled::PolylineCurve::new(
            PolylineSamples::Parameterized {
                vertices: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)]
                    .into_iter()
                    .zip(vec![1.0, 3.0])
                    .map(|(point, parameter)| PolylineVertex { parameter, point })
                    .collect::<Vec<_>>()
                    .try_into()
                    .expect("nonempty polyline fixture"),
            },
            0.01,
        )
        .unwrap(),
    ));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &increasing,
            2.0
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(1.0, 0.0, 0.0))
    );

    let decreasing = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
        crate::geometry::sampled::PolylineCurve::new(
            PolylineSamples::Parameterized {
                vertices: vec![Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)]
                    .into_iter()
                    .zip(vec![3.0, 1.0])
                    .map(|(point, parameter)| PolylineVertex { parameter, point })
                    .collect::<Vec<_>>()
                    .try_into()
                    .expect("nonempty polyline fixture"),
            },
            0.01,
        )
        .unwrap(),
    ));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &decreasing,
            2.5
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.5, 0.0, 0.0))
    );
}

#[test]
fn analytic_surface_points_that_overflow_report_the_non_finite_point() {
    use crate::eval::EvaluationFailure;

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    let budget = cadmpeg_core::decode::WorkBudget::new(64);
    // A finite origin and a finite in-plane displacement sum past the finite
    // range on every surface route.
    let overflowed = |point: Result<_, EvaluationFailure<Point3>>| {
        matches!(point, Err(EvaluationFailure::NonFinite(point))
            if point.x.is_nan() && point.y == 0.0 && point.z == 0.0)
    };
    assert!(overflowed(crate::eval::decode::surface_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &plane,
        f64::MAX,
        0.0
    )));
    assert!(overflowed(
        crate::eval::admission::EvaluationAdmission::Standard.within_work_slice(
            &budget,
            |admission| crate::eval::decode::surface_point(admission, &plane, f64::MAX, 0.0)
        )
    ));
    assert_eq!(
        crate::eval::decode::surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &plane,
            -f64::MAX,
            0.0
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.0, 0.0, 0.0))
    );
    assert_eq!(
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| crate::eval::decode::surface_point(
                admission,
                &plane,
                -f64::MAX,
                0.0
            ))
            .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.0, 0.0, 0.0))
    );
}

/// A plane whose points at `u` beyond `2^970` overflow: its origin is the
/// largest finite x coordinate.
fn overflowing_plane() -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            Point3::new(f64::MAX, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

#[test]
fn a_placed_surface_reports_the_point_its_placement_reaches_where_its_basis_point_overflows() {
    use crate::eval::EvaluationFailure;

    let placed = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
        crate::geometry::PlacedSurface::try_new(
            Box::new(overflowing_plane()),
            crate::transform::Transform::affine([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 1.0],
            ])
            .expect("affine transform"),
        )
        .expect("placed surface"),
    ));
    let budget = cadmpeg_core::decode::WorkBudget::new(64);
    // The basis point has no finite x coordinate, and the placement's plain
    // row products carry it into every coordinate.
    for point in [
        crate::eval::decode::surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &placed,
            f64::MAX,
            0.0,
        ),
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| {
                crate::eval::decode::surface_point(admission, &placed, f64::MAX, 0.0)
            }),
    ] {
        assert!(
            matches!(point, Err(EvaluationFailure::NonFinite(point))
                if point.x.is_nan() && point.y.is_nan() && point.z.is_nan()),
            "{point:?}"
        );
    }
    assert_eq!(
        crate::eval::decode::surface_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &placed,
            -f64::MAX,
            0.0
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(0.0, 0.0, 1.0))
    );
}

#[test]
fn an_arena_surface_point_that_overflows_reports_the_non_finite_point() {
    use crate::eval::model_surface_point_by_id;
    use crate::eval::EvaluationFailure;

    let mut ir = crate::CadIr::empty();
    let surface_id = crate::ids::SurfaceId::mint("test:model:surface#overflow".to_string())
        .expect("valid identity");
    ir.geometry.surfaces.push(crate::geometry::Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(overflowing_plane()),
        source_object: None,
    });
    let index = crate::index::ModelIndex::build(&ir);
    let budget = cadmpeg_core::decode::WorkBudget::new(64);
    for point in [
        model_surface_point_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &surface_id,
            f64::MAX,
            2.0,
        ),
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| {
                model_surface_point_by_id(admission, &index, &surface_id, f64::MAX, 2.0)
            }),
    ] {
        assert!(
            matches!(point, Err(EvaluationFailure::NonFinite(point))
                if point.x.is_nan() && point.y == 2.0 && point.z == 0.0),
            "{point:?}"
        );
    }
}

#[test]
fn a_line_pcurve_whose_point_overflows_reports_the_non_finite_point() {
    use crate::eval::EvaluationFailure;
    use crate::geometry::pcurve::{LinePcurve, PcurveGeometry};
    use crate::math::Point2;

    let line = PcurveGeometry::Line(
        LinePcurve::try_new(Point2::new(f64::MAX, 0.0), Point2::new(1.0, 0.0)).unwrap(),
    );
    assert_eq!(
        crate::eval::decode::pcurve_uv(
            crate::eval::admission::EvaluationAdmission::Standard,
            &line,
            f64::MAX
        ),
        Err(EvaluationFailure::NonFinite(Point2::new(
            f64::INFINITY,
            0.0
        )))
    );
}

#[test]
fn conic_arms_refuse_points_and_derivatives_that_overflow() {
    use crate::eval::curve_second_derivative;
    use crate::eval::EvaluationFailure;
    use crate::geometry::analytic::{CircleCurve, EllipseCurve, HyperbolaCurve, ParabolaCurve};
    let overflows = |point| matches!(point, Err(EvaluationFailure::NonFinite(_)));

    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let edge = Point3::new(f64::MAX, 0.0, 0.0);
    let origin = Point3::new(0.0, 0.0, 0.0);
    let solved = CurveGeometry::Solved;

    // A finite center and a finite radial term sum past the finite range.
    let circle = solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(edge, axis, reference, 1.0e308).unwrap(),
    ));
    assert!(overflows(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        0.0
    )));
    assert!(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        std::f64::consts::PI
    )
    .is_ok());
    let ellipse = solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(edge, axis, reference, 1.0e308, 1.0).unwrap(),
    ));
    assert!(overflows(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        0.0
    )));
    assert!(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        std::f64::consts::PI
    )
    .is_ok());
    let parabola = solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(edge, axis, reference, 1.0).unwrap(),
    ));
    assert!(overflows(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        1.0e154
    )));
    assert!(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        0.0
    )
    .is_ok());
    let hyperbola = solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(edge, axis, reference, 1.0e308, 1.0).unwrap(),
    ));
    assert!(overflows(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.0
    )));
    let centered = solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(origin, axis, reference, 1.0e308, 1.0).unwrap(),
    ));
    assert!(crate::eval::decode::curve_point(
        crate::eval::admission::EvaluationAdmission::Standard,
        &centered,
        0.0
    )
    .is_ok());

    // A frame direction admitted within the unit tolerance but longer than
    // one carries a largest-radius derivative term past the finite range.
    let stretched = Vector3::new(1.0 + 5.0e-10, 0.0, 0.0);
    let circle = solved(SolvedCurveGeometry::Circle(
        CircleCurve::try_new(origin, axis, stretched, f64::MAX).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        0.0
    )
    .is_err());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        0.0
    )
    .is_err());
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        std::f64::consts::FRAC_PI_4
    )
    .is_ok());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &circle,
        std::f64::consts::FRAC_PI_4
    )
    .is_ok());
    let ellipse = solved(SolvedCurveGeometry::Ellipse(
        EllipseCurve::try_new(origin, axis, stretched, f64::MAX, 1.0).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        std::f64::consts::FRAC_PI_2
    )
    .is_err());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        0.0
    )
    .is_err());
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &ellipse,
        std::f64::consts::FRAC_PI_4
    )
    .is_ok());
    let parabola = solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(origin, axis, stretched, 0.5 * f64::MAX).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        1.0
    )
    .is_err());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        0.0
    )
    .is_err());
    let parabola = solved(SolvedCurveGeometry::Parabola(
        ParabolaCurve::try_new(origin, axis, reference, 0.5 * f64::MAX).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        0.5
    )
    .is_ok());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &parabola,
        0.0
    )
    .is_ok());
    let hyperbola = solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(origin, axis, stretched, 1.0, f64::MAX).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.0
    )
    .is_err());
    let hyperbola = solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(origin, axis, stretched, f64::MAX, 1.0).unwrap(),
    ));
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.0
    )
    .is_err());
    let hyperbola = solved(SolvedCurveGeometry::Hyperbola(
        HyperbolaCurve::try_new(origin, axis, reference, 1.0, f64::MAX).unwrap(),
    ));
    assert!(crate::eval::decode::curve_tangent(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.0
    )
    .is_ok());
    assert!(curve_second_derivative(
        crate::eval::admission::EvaluationAdmission::Standard,
        &hyperbola,
        0.0
    )
    .is_ok());
}

#[test]
fn curve_evaluators_hand_back_admitted_values_and_refuse_overflow() {
    use crate::units::{FinitePoint3, FiniteVector3};

    let line = |origin: Point3| {
        SolvedCurveGeometry::Line(
            crate::geometry::analytic::LineCurve::try_new(origin, Vector3::new(1.0, 0.0, 0.0))
                .unwrap(),
        )
    };
    let near_edge = CurveGeometry::Solved(line(Point3::new(f64::MAX, 0.0, 0.0)));
    assert_eq!(
        crate::eval::decode::curve_point(
            crate::eval::admission::EvaluationAdmission::Standard,
            &near_edge,
            0.0
        )
        .ok(),
        FinitePoint3::new(Point3::new(f64::MAX, 0.0, 0.0))
    );
    assert!(matches!(
        crate::eval::decode::curve_point(crate::eval::admission::EvaluationAdmission::Standard, &near_edge, f64::MAX),
        Err(crate::eval::EvaluationFailure::NonFinite(point))
            if point.x.is_nan() && point.y == 0.0 && point.z == 0.0
    ));
    assert_eq!(
        crate::eval::decode::curve_tangent(
            crate::eval::admission::EvaluationAdmission::Standard,
            &near_edge,
            0.0
        )
        .ok(),
        FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0))
    );

    let stretch = crate::transform::Transform::affine([
        [f64::MAX, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("affine transform");
    let placed = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        crate::geometry::PlacedCurve::try_new(Box::new(line(Point3::new(0.0, 1.0, 0.0))), stretch)
            .expect("placed curve"),
    ));
    let budget = cadmpeg_core::decode::WorkBudget::new(64);
    assert_eq!(
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| crate::eval::decode::curve_point(
                admission, &placed, 0.0
            ))
            .ok(),
        FinitePoint3::new(Point3::new(0.0, 1.0, 0.0))
    );
    assert_eq!(
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| crate::eval::decode::curve_tangent(
                admission, &placed, 0.0
            ))
            .ok(),
        FiniteVector3::new(Vector3::new(f64::MAX, 0.0, 0.0))
    );
    assert_eq!(
        crate::eval::admission::EvaluationAdmission::Standard
            .within_work_slice(&budget, |admission| crate::eval::decode::curve_point(
                admission, &placed, 2.0
            )),
        Err(crate::eval::EvaluationFailure::NonFinite(Point3::new(
            f64::INFINITY,
            1.0,
            0.0
        )))
    );

    let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    ));
    assert_eq!(
        crate::eval::analytic_surface_parameters(&plane, Point3::new(2.0, -3.0, 5.0)),
        crate::units::FinitePoint2::new(crate::math::Point2::new(2.0, -3.0))
    );
    assert_eq!(
        crate::eval::analytic_surface_parameters(&plane, Point3::new(f64::MAX, 0.0, 0.0)),
        crate::units::FinitePoint2::new(crate::math::Point2::new(f64::MAX, 0.0))
    );
}

#[test]
fn analytic_parameters_are_finite_where_their_quotients_overflow() {
    use crate::eval::analytic_surface_parameters_solved;

    // Over a subnormal radius the projections overflow to infinities; the
    // angle of two infinities is still finite.
    let cylinder = SolvedSurfaceGeometry::Cylinder(
        crate::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0e-310,
        )
        .unwrap(),
    );
    let parameters =
        analytic_surface_parameters_solved(&cylinder, Point3::new(1.0e10, 1.0e10, 2.0)).unwrap();
    assert_eq!(
        parameters.get(),
        crate::math::Point2::new(std::f64::consts::FRAC_PI_4, 2.0)
    );

    // The hypotenuse of the two largest finite coordinates overflows; the
    // latitude over it is zero.
    let sphere = SolvedSurfaceGeometry::Sphere(
        crate::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    );
    let parameters =
        analytic_surface_parameters_solved(&sphere, Point3::new(f64::MAX, f64::MAX, 1.0)).unwrap();
    assert_eq!(
        parameters.get(),
        crate::math::Point2::new(std::f64::consts::FRAC_PI_4, 0.0)
    );

    let torus = SolvedSurfaceGeometry::Torus(
        crate::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0e-310,
        )
        .unwrap(),
    );
    let parameters =
        analytic_surface_parameters_solved(&torus, Point3::new(f64::MAX, f64::MAX, 1.0)).unwrap();
    assert_eq!(
        parameters.get(),
        crate::math::Point2::new(std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_4)
    );
}

#[test]
fn analytic_surface_uv_accepts_finite_nonzero_carrier_scales() {
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::analytic_surface_parameters;
    use crate::eval::decode::surface_point;

    let tiny = 1e-200;
    let cone = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
        crate::geometry::analytic::ConeSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
            tiny,
            std::f64::consts::FRAC_PI_6,
        )
        .expect("valid ConeSurface fixture"),
    ));
    let cone_point = surface_point(EvaluationAdmission::Standard, &cone, 0.5, 1.0)
        .expect("cone point")
        .get();
    let cone_uv = analytic_surface_parameters(&cone, cone_point).expect("cone parameters");
    assert!((cone_uv.u - 0.5).abs() < 1.0e-12);
    assert_eq!(cone_uv.v, 1.0);

    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        crate::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            -tiny,
        )
        .expect("valid SphereSurface fixture"),
    ));
    let sphere_point = surface_point(EvaluationAdmission::Standard, &sphere, 0.5, 0.25)
        .expect("sphere point")
        .get();
    let sphere_uv = analytic_surface_parameters(&sphere, sphere_point).expect("sphere parameters");
    assert!((sphere_uv.u - 0.5).abs() < 1.0e-12);
    assert!((sphere_uv.v - 0.25).abs() < 1.0e-12);
}

#[test]
fn sphere_parameters_give_back_the_point_for_either_sign_of_the_radius() {
    use crate::eval::analytic_surface_parameters_solved;

    let sphere = |radius: f64| {
        SolvedSurfaceGeometry::Sphere(
            crate::geometry::analytic::SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
            )
            .unwrap(),
        )
    };
    let point = Point3::new(1.2, 0.0, 1.6);
    let latitude = 0.8_f64.asin();
    for (radius, u, v) in [
        (2.0, 0.0, latitude),
        (-2.0, std::f64::consts::PI, -latitude),
    ] {
        let parameters = analytic_surface_parameters_solved(&sphere(radius), point)
            .unwrap()
            .get();
        assert!((parameters.u - u).abs() < 1.0e-12);
        assert!((parameters.v - v).abs() < 1.0e-12);
    }
}

#[test]
fn a_subset_whose_support_parameter_overflows_reports_the_support_evaluation() {
    use crate::eval::EvaluationFailure;
    use crate::geometry::ProceduralSurface;

    let base_id =
        crate::ids::SurfaceId::mint("test:model:entity#far-base").expect("valid identity");
    let subset_id =
        crate::ids::SurfaceId::mint("test:model:entity#far-subset").expect("valid identity");
    let subset_construction =
        crate::ids::ProceduralSurfaceId::mint("test:model:entity#far-subset-construction")
            .expect("valid identity");
    let plane = SolvedSurfaceGeometry::Plane(
        crate::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    );
    let mut ir = crate::CadIr::empty();
    ir.geometry.surfaces = vec![
        crate::geometry::Surface {
            id: base_id.clone(),
            geometry: SurfaceGeometry::Solved(plane.clone()),
            source_object: None,
        },
        crate::geometry::Surface {
            id: subset_id.clone(),
            geometry: SurfaceGeometry::Solved(plane),
            source_object: None,
        },
    ];
    // The u range runs down from 1e308 while its sense runs up, so the
    // support parameter at the far end of the span is 2e308.
    ir.geometry
        .add_procedural_surface(&subset_id, procedural_surface! {
                id: subset_construction,
                definition: crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Subset(crate::geometry::surface_payloads::SubsetSurfaceConstruction::try_new(base_id, [[1.0e308, 0.0], [0.0, 1.0]], Some(true), None, None).unwrap()),
                cache_fit_tolerance: None,
                record_bounds: None,
            })
        .expect("subset surface exists and has no procedural construction");

    let index = crate::index::ModelIndex::build(&ir);
    assert!(
        matches!(
            crate::eval::model_surface_point_by_id(
                crate::eval::admission::EvaluationAdmission::Standard,
                &index,
                &subset_id,
                1.0e308,
                0.5
            ),
            Err(EvaluationFailure::NonFinite(_))
        ),
        "{:?}",
        crate::eval::model_surface_point_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &subset_id,
            1.0e308,
            0.5
        )
    );
    assert_eq!(
        crate::eval::model_surface_point_by_id(
            crate::eval::admission::EvaluationAdmission::Standard,
            &index,
            &subset_id,
            0.0,
            0.5
        )
        .map(crate::units::FinitePoint3::get),
        Ok(Point3::new(1.0e308, 0.5, 0.0))
    );
}

#[test]
fn spindle_torus_parameters_return_points_on_both_sheets() {
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::analytic_surface_parameters_solved;
    use crate::eval::decode::surface_point_solved;

    // Major radius 0.4 below the tube radius 0.5: the inner sheet runs
    // where `0.4 + 0.5 cos v < 0`, across the axis from its tube center.
    let torus = SolvedSurfaceGeometry::Torus(
        crate::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            0.4,
            0.5,
        )
        .unwrap(),
    );
    for (u, v) in [(0.7, 0.3), (2.0, 2.9), (4.0, 3.3), (5.5, -2.8)] {
        let point = surface_point_solved(EvaluationAdmission::Standard, &torus, u, v)
            .unwrap()
            .get();
        let parameters = analytic_surface_parameters_solved(&torus, point)
            .unwrap()
            .get();
        let found = surface_point_solved(
            EvaluationAdmission::Standard,
            &torus,
            parameters.u,
            parameters.v,
        )
        .unwrap()
        .get();
        assert!(
            found.distance(point) < 1.0e-12,
            "({u}, {v}) -> {parameters:?}"
        );
    }
}

#[test]
fn a_spindle_torus_inverse_selects_the_tube_circle_that_carries_the_point() {
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::analytic_surface_parameters_solved;
    use crate::eval::decode::surface_point;
    for reversed in [false, true] {
        let base = crate::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            crate::math::Vector3::new(0.0, 0.0, 1.0),
            crate::math::Vector3::new(1.0, 0.0, 0.0),
            1.0,
            2.0,
        )
        .unwrap();
        let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            crate::geometry::analytic::TorusSurface::with_parameter_frame_reversed(
                base.center(),
                *base.frame(),
                base.major_radius(),
                base.minor_radius(),
                reversed,
            ),
        ));
        let SurfaceGeometry::Solved(solved) = &surface else {
            panic!("a solved torus")
        };
        for (u, v) in [(0.3, 2.5), (0.3, 0.5), (4.0, -2.2)] {
            let point = surface_point(EvaluationAdmission::Standard, &surface, u, v)
                .unwrap()
                .get();
            let uv = analytic_surface_parameters_solved(solved, point)
                .unwrap()
                .get();
            let back = surface_point(EvaluationAdmission::Standard, &surface, uv.u, uv.v)
                .unwrap()
                .get();
            assert!(
                Point3::distance(back, point) <= 1.0e-12,
                "reversed {reversed}, ({u}, {v}) maps back {back:?} for {point:?}"
            );
        }
    }
}
