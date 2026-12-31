use super::*;
use crate::families::b5::graph::B5PcurveParameterization;
use crate::test_support::test_b5;

#[test]
fn non_line_pcurve_on_nurbs_surface_fits_and_reports_loss() {
    crate::test_support::with_service_context(|ctx| {
        let surface = NurbsSurface::from_lanes(
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
                vec![
                    vec![point3([0.0, 0.0, 0.0]), point3([0.0, 1.0, 0.0])],
                    vec![point3([1.0, 0.0, 0.0]), point3([1.0, 1.0, 1.0])],
                ],
                None,
            ),
            false,
        )
        .expect("surface");
        let pcurve = B5Pcurve {
            object_id: 1,
            surface: 2,
            degree: 2,
            distinct_knots: test_b5::finite_lane(&[0.0, 1.0]),
            multiplicities: vec![3, 3],
            control_points: vec![
                test_b5::finite_vector([0.0, 0.0]),
                test_b5::finite_vector([0.5, 1.0]),
                test_b5::finite_vector([1.0, 0.0]),
            ],
            weights: None,
            parameter_range: None,
            parameterization: B5PcurveParameterization::Native,
            class_21_suffix_scalar: None,
            lifted_endpoints: None,
        };
        let mut refusal = crate::nurbs::LaneRefusals::default();
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))) = parameterized_lift(
            ctx,
            &pcurve,
            &B5Surface::Nurbs(surface),
            &std::collections::BTreeMap::new(),
            &mut refusal,
        )
        .expect("budget") else {
            panic!("fitted curve");
        };
        assert_eq!(curve.degree(), 5);
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|note| note.code.local_code()
            == "geometry.directrix-curve-fitted"
            && note.message.contains("pcurve lift")
            && note.message.contains("object id 1")));
    });
}

#[test]
fn constant_v_line_on_cylinder_lifts_to_circle() {
    crate::test_support::with_service_context(|ctx| {
        let cylinder = B5Surface::Cylinder {
            origin: test_b5::point([0.0, 0.0, 0.0]),
            frame: cadmpeg_ir::scalar::OrthonormalFrame3::IDENTITY,
            radius: PositiveLength::new(2.0).expect("radius"),
            u_range: test_b5::increasing([0.0, 4.0]),
            v_range: test_b5::increasing([-1.0, 1.0]),
            angular_scale: test_b5::finite(1.0),
            chart_origin: test_b5::finite(0.0),
            chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
        };
        let pcurve = B5Pcurve {
            object_id: 2,
            surface: 3,
            degree: 1,
            distinct_knots: test_b5::finite_lane(&[0.0, 1.0]),
            multiplicities: vec![2, 2],
            control_points: vec![
                test_b5::finite_vector([0.0, 0.0]),
                test_b5::finite_vector([1.0, 0.0]),
            ],
            weights: None,
            parameter_range: None,
            parameterization: B5PcurveParameterization::Native,
            class_21_suffix_scalar: None,
            lifted_endpoints: None,
        };
        let mut refusal = crate::nurbs::LaneRefusals::default();
        let lifted = parameterized_lift(
            ctx,
            &pcurve,
            &cylinder,
            &std::collections::BTreeMap::new(),
            &mut refusal,
        )
        .expect("budget");
        assert!(
            matches!(
                lifted,
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)))
            ),
            "expected circular directrix on cylinder, got {lifted:?}"
        );
    });
}

#[test]
fn constant_u_line_on_left_handed_cone_matches_surface_chart() {
    crate::test_support::with_service_context(|_ctx| {
        let frame = cadmpeg_ir::scalar::OrthonormalFrame3::IDENTITY;
        let cone = B5Surface::Cone {
            origin: test_b5::point([0.0, 0.0, 0.0]),
            frame,
            direction_y: test_b5::unit([0.0, -1.0, 0.0]),
            radial_angle: cadmpeg_ir::scalar::PositiveAngle::new(std::f64::consts::FRAC_PI_4)
                .expect("angle"),
            reference_radius: test_b5::finite(2.0),
            angular_range: test_b5::increasing([0.0, 2.0]),
            slant_range: test_b5::increasing([-1.0, 1.0]),
            slant_shift: test_b5::finite(0.0),
            angular_scale: test_b5::positive(1.0),
            angular_domain: test_b5::increasing([0.0, 2.0]),
            surface: None,
            chart_scale: cadmpeg_ir::scalar::PositiveReal::ONE,
        };
        let pcurve = B5Pcurve {
            object_id: 3,
            surface: 4,
            degree: 1,
            distinct_knots: test_b5::finite_lane(&[0.0, 1.0]),
            multiplicities: vec![2, 2],
            control_points: vec![
                test_b5::finite_vector([0.5, 0.0]),
                test_b5::finite_vector([0.5, 1.0]),
            ],
            weights: None,
            parameter_range: None,
            parameterization: B5PcurveParameterization::Native,
            class_21_suffix_scalar: None,
            lifted_endpoints: None,
        };
        let lifted = revolved_isocurve(&pcurve, &cone).expect("left-handed cone isocurve");
        let SolvedCurveGeometry::Line(line) = lifted else {
            panic!("expected generator line on left-handed cone, got {lifted:?}");
        };
        let expected =
            crate::families::b5::graph::analytic_point(&cone, [0.5, 0.0]).expect("cone point");
        let actual = line.origin().get();
        let dist = ((actual.x - expected[0]).powi(2)
            + (actual.y - expected[1]).powi(2)
            + (actual.z - expected[2]).powi(2))
        .sqrt();
        assert!(
            dist < 1.0e-9,
            "left-handed cone line must match analytic_point: dist={dist}, actual={actual:?}, expected={expected:?}"
        );
    });
}

#[test]
fn pcurve_on_revolution_surface_fits_and_reports_loss() {
    crate::test_support::with_service_context(|ctx| {
        let profile = crate::families::b5::graph::B5Profile::Line {
            point: test_b5::point([2.0, 0.0, 0.0]),
            direction: cadmpeg_ir::scalar::FiniteVector3::new(cadmpeg_ir::math::Vector3::new(
                0.0, 0.0, 1.0,
            ))
            .expect("finite"),
            parameter_range: test_b5::increasing([-1.0, 1.0]),
        };
        let profiles = std::collections::BTreeMap::from([(9, profile)]);
        let surface = B5Surface::Revolution {
            profile_curve: 9,
            axis_origin: test_b5::point([0.0, 0.0, 0.0]),
            axis_direction: test_b5::unit([0.0, 0.0, 1.0]),
            profile_range: test_b5::increasing([-1.0, 1.0]),
            angular_range: test_b5::increasing([0.0, std::f64::consts::PI]),
            angular_scale: test_b5::positive(1.0),
        };
        let pcurve = B5Pcurve {
            object_id: 5,
            surface: 6,
            degree: 2,
            distinct_knots: test_b5::finite_lane(&[0.0, 1.0]),
            multiplicities: vec![3, 3],
            control_points: vec![
                test_b5::finite_vector([-0.5, 0.0]),
                test_b5::finite_vector([0.0, 0.5]),
                test_b5::finite_vector([0.5, 1.0]),
            ],
            weights: None,
            parameter_range: None,
            parameterization: B5PcurveParameterization::Native,
            class_21_suffix_scalar: None,
            lifted_endpoints: None,
        };
        let mut refusal = crate::nurbs::LaneRefusals::default();
        let lifted =
            parameterized_lift(ctx, &pcurve, &surface, &profiles, &mut refusal).expect("budget");
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))) = lifted else {
            panic!("expected fitted NURBS curve on revolution surface, got {lifted:?}");
        };
        let notes = refusal.take_notes();
        assert!(notes.iter().any(|note| {
            note.code.local_code() == "geometry.directrix-curve-fitted"
                && note.message.contains("revolution")
        }));
    });
}
