// SPDX-License-Identifier: Apache-2.0
use super::super::{
    analytic_rolling_ball_surface, rational_four_arc_circle, reverse_procedural_curve_definition,
};
use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};

#[test]
fn cacheless_helix_reversal_admits_a_zero_radius_at_the_interval_end() {
    let helix = HelixCurveConstruction::try_new(
        [0.0, std::f64::consts::TAU],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, 1.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        -1.0,
        None,
    )
    .unwrap();
    let mut definition = ProceduralCurveDefinition::Helix(helix);
    reverse_procedural_curve_definition(&mut definition).unwrap();
    let ProceduralCurveDefinition::Helix(reversed) = definition else {
        panic!("helix definition");
    };
    assert_eq!(reversed.angle_range().get(), [-std::f64::consts::TAU, -0.0]);
    assert_eq!(reversed.apex_factor().get(), 1.0);
}

fn circle(radius: f64, z: f64, distortion: f64) -> NurbsCurve {
    let mut points = [
        [1., 0.],
        [1., 1.],
        [0., 1.],
        [-1., 1.],
        [-1., 0.],
        [-1., -1.],
        [0., -1.],
        [1., -1.],
        [1., 0.],
    ]
    .into_iter()
    .map(|[x, y]| Point3::new(radius * x, radius * y, z))
    .collect::<Vec<_>>();
    points[1].x += distortion;
    NurbsCurve::from_lanes(
        2,
        vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.],
        points,
        Some(
            (0..9)
                .map(|i| {
                    if i % 2 == 0 {
                        1.
                    } else {
                        std::f64::consts::FRAC_1_SQRT_2
                    }
                })
                .collect(),
        ),
        false,
    )
    .unwrap()
}
#[test]
fn numerical_followup_circle_recognition_preserves_relative_shape() {
    for radius in [1e-200, 1e-8, 1.0, 1e150] {
        assert!(rational_four_arc_circle(&circle(radius, 0., 0.)).is_some());
        assert!(rational_four_arc_circle(&circle(radius, 0., 0.004 * radius)).is_none());
    }
}
#[test]
fn numerical_followup_rolling_ball_requires_tangent_supports() {
    for radius in [1e-8, 1.0] {
        let axis = Vector3::new(0., 0., 1.);
        let reference = Vector3::new(1., 0., 0.);
        for mismatch in [0.0, 0.005 * radius] {
            let supports = [
                Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                    PlaneSurface::try_new(Point3::new(0., 0., 0.), axis, reference).unwrap(),
                ))),
                Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                    CylinderSurface::try_new(
                        Point3::new(0., 0., 0.),
                        axis,
                        reference,
                        2. * radius + mismatch,
                    )
                    .unwrap(),
                ))),
            ];
            let result = analytic_rolling_ball_surface(
                &supports,
                None,
                &circle(3. * radius, radius, 0.),
                radius,
            );
            assert_eq!(result.is_some(), mismatch == 0.);
        }
    }
}

#[test]
fn numerical_audit_pcurve_ranges_keep_active_domain_and_nonzero_intervals() {
    use crate::sab::{Record, Token};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::Sense;
    let points = vec![Point2::new(0., 0.), Point2::new(1., 0.)];
    for d in [1., 1e-16] {
        let c =
            PcurveNurbs::from_lanes(1, vec![0., 0., d, d], points.clone(), None, false).unwrap();
        let edge = Record {
            index: 1,
            name: "edge".into(),
            tokens: vec![
                Token::Ref(-1),
                Token::Long(-1),
                Token::Ref(-1),
                Token::Ref(2),
                Token::Double(2. * d),
                Token::Ref(3),
                Token::Double(3. * d),
                Token::Ref(-1),
                Token::Ref(4),
                Token::False,
            ]
            .into(),
            offset: 0,
            len: 0,
        };
        assert_eq!(
            super::super::coedge_pcurve_interval(&c, Some(&edge), Sense::Forward, false),
            (Some([0., d]), true)
        );
    }
    let c = PcurveNurbs::from_lanes(1, vec![-1., 0., 1., 2.], points, None, false).unwrap();
    assert_eq!(
        super::super::coedge_pcurve_interval(&c, None, Sense::Forward, false),
        (Some([0., 1.]), false)
    );
}

#[test]
fn coedge_pcurve_interval_shifts_periodic_edge_range_into_pcurve_domain() {
    use crate::sab::{Record, Token};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::Sense;
    let pi = std::f64::consts::PI;
    let tau = std::f64::consts::TAU;
    let first = 2.98;
    let last = 0.06 + tau;
    let points = vec![Point2::new(0., 0.), Point2::new(1., 0.)];
    let pcurve =
        PcurveNurbs::from_lanes(1, vec![first, first, last, last], points, None, false).unwrap();
    let edge = Record {
        index: 1,
        name: "tedge".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Double(-pi),
            Token::Ref(3),
            Token::Double(0.06),
            Token::Ref(-1),
            Token::Ref(4),
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    assert_eq!(
        super::super::coedge_pcurve_interval_with_period(
            &pcurve,
            Some(&edge),
            Sense::Forward,
            false,
            Some(tau),
        ),
        (Some([pi, 0.06 + tau]), false)
    );
    assert_eq!(
        super::super::coedge_pcurve_interval_with_period(
            &pcurve,
            Some(&edge),
            Sense::Forward,
            false,
            None,
        ),
        (Some([first, last]), true)
    );
    let wider_edge = Record {
        index: 2,
        name: "tedge".into(),
        tokens: vec![
            Token::Ref(-1),
            Token::Long(-1),
            Token::Ref(-1),
            Token::Ref(2),
            Token::Double(-pi),
            Token::Ref(3),
            Token::Double(pi),
            Token::Ref(-1),
            Token::Ref(4),
            Token::False,
        ]
        .into(),
        offset: 0,
        len: 0,
    };
    assert_eq!(
        super::super::coedge_pcurve_interval_with_period(
            &pcurve,
            Some(&wider_edge),
            Sense::Forward,
            false,
            Some(tau),
        ),
        (Some([first, last]), true)
    );
}
