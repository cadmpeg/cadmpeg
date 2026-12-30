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
        let Some(CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve))) =
            parameterized_lift(ctx, &pcurve, &B5Surface::Nurbs(surface), &mut refusal)
                .expect("budget")
        else {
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
        let lifted = parameterized_lift(ctx, &pcurve, &cylinder, &mut refusal).expect("budget");
        assert!(
            matches!(
                lifted,
                Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(_)))
            ),
            "expected circular directrix on cylinder, got {lifted:?}"
        );
    });
}
