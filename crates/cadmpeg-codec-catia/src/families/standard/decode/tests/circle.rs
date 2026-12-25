use crate::families::standard::decode::edge_geometry::build_standard_edge_curve;
use crate::families::standard::decode::tests::standard_pcurve_geometry;
use crate::families::standard::records::StandardCurveSupport;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::AnnotationBuilder;
use std::collections::HashMap;

#[test]
fn standard_circle_without_an_admissible_plane_normal_retains_unknown_carrier() {
    let mut ir = CadIr::empty();
    let center = Point3::new(0.0, 2.0, 3.0);
    let radius = 2.0;
    ir.geometry.points.extend(
        [
            Point3::new(center.x, center.y, center.z - radius),
            Point3::new(center.x, center.y, center.z + radius),
        ]
        .into_iter()
        .enumerate()
        .map(|(index, position)| {
            Point::new(
                PointId::mint(format!("catia:test:point#point-{index}")).expect("identity grammar"),
                cadmpeg_ir::units::FinitePoint3::new(position)
                    .expect("a finite position is a point"),
                None,
            )
        }),
    );
    let sphere_geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid SphereSurface fixture"),
    ));
    let surface_ids = [
        SurfaceId::mint("catia:test:surface#sphere-0".to_string()).expect("identity grammar"),
        SurfaceId::mint("catia:test:surface#sphere-1".to_string()).expect("identity grammar"),
    ];
    ir.geometry
        .surfaces
        .extend(surface_ids.iter().cloned().map(|id| Surface {
            id,
            geometry: sphere_geometry.clone(),
            source_object: None,
        }));
    let bindings = [
        (surface_ids[0].clone(), false, 0),
        (surface_ids[1].clone(), false, 1),
    ];
    let surface_indices = HashMap::from([(surface_ids[0].clone(), 0), (surface_ids[1].clone(), 1)]);
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 1],
        geometry: super::checked_circle(center, radius),
    };

    let (curve, range) = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        build_standard_edge_curve(
            ctx,
            crate::families::standard::decode::edge_geometry::BuildStandardEdgeCurveInputs {
                ir: &mut ir,
                annotations: &mut AnnotationBuilder::new(),
                bindings: &bindings,
                surface_indices: &surface_indices,
                brep: &[],
                support: &support,
                points: [0, 1],
                face_bounds: &[],
                native_support: None,
                limit_curve: None,
                refusal: &mut crate::nurbs::LaneRefusals::new(),
                admission: &mut admission,
            },
        )
    })
    .expect("valid source object identity");
    let curve = curve.expect("the serialized circle retains a carrier identity");
    assert_eq!(range, None);
    assert!(matches!(
        ir.geometry
            .curves
            .iter()
            .find(|candidate| candidate.id == curve),
        Some(Curve {
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { .. }),
            ..
        })
    ));
}

#[test]
fn unknown_standard_circle_carrier_does_not_create_a_sphere_pcurve() {
    let center = Point3::new(0.0, 2.0, 3.0);
    let radius = 2.0;
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            center,
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid SphereSurface fixture"),
    ));
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 1],
        geometry: super::checked_circle(center, radius),
    };
    let unknown = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });

    assert!(standard_pcurve_geometry(
        &surface,
        &support,
        Point3::new(center.x, center.y, center.z - radius),
        Point3::new(center.x, center.y, center.z + radius),
        None,
        Some(&unknown),
        &mut crate::nurbs::LaneRefusals::new(),
    )
    .is_none());
}

#[test]
fn analytic_membership_preserves_radial_distance_at_large_axial_offsets() {
    use crate::families::standard::decode::edge_geometry::circle_axis_from_carrier;
    use crate::families::standard::decode::edge_geometry::point_on_surface;
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, SphereSurface};
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let x_axis = Vector3::new(1.0, 0.0, 0.0);
    let cylinder = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
        CylinderSurface::try_new(origin, axis, x_axis, 1.0).expect("unit cylinder frame is valid"),
    ));
    for axial in [0.0, 1e8, 1e200] {
        assert_eq!(
            point_on_surface(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                Point3::new(1.0, 0.0, axial),
                &cylinder
            ),
            Ok(true)
        );
        assert_eq!(
            point_on_surface(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                Point3::new(2.0, 0.0, axial),
                &cylinder
            ),
            Ok(false)
        );
    }
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        SphereSurface::try_new(origin, axis, x_axis, 1.0).expect("unit sphere frame is valid"),
    ));
    assert!(circle_axis_from_carrier(Point3::new(1e200, 0.0, 0.0), 1.0, &sphere).is_none());
    assert!(circle_axis_from_carrier(Point3::new(0.0, 0.0, 0.6), 0.8, &sphere).is_some());
}

#[test]
fn sphere_section_axis_preserves_a_subnormal_center_offset() {
    use crate::families::standard::decode::edge_geometry::circle_axis_from_carrier;
    let sphere = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("unit sphere frame is valid"),
    ));
    assert_eq!(
        circle_axis_from_carrier(Point3::new(0.0, 0.0, 1e-310), 1.0, &sphere)
            .map(cadmpeg_ir::math::Vector3::from),
        Some(Vector3::new(0.0, 0.0, 1.0))
    );
}

#[test]
fn analytic_curve_angles_preserve_extreme_radii() {
    use cadmpeg_ir::geometry::{
        analytic::{CircleCurve, EllipseCurve},
        CurveGeometry, SolvedCurveGeometry,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    for radius in [1e-200, 1.0, 1e200] {
        let center = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        for geometry in [
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(center, axis, reference, radius).expect("valid test circle"),
            )),
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                EllipseCurve::try_new(center, axis, reference, radius, 0.5 * radius)
                    .expect("valid test ellipse"),
            )),
        ] {
            assert_eq!(
                crate::families::standard::decode::edge_geometry::standard_analytic_curve_angle(
                    &geometry,
                    Point3::new(radius, 0.0, 0.0)
                ),
                Some(0.0)
            );
            assert!(
                crate::families::standard::decode::edge_geometry::standard_analytic_curve_angle(
                    &geometry,
                    Point3::new(2.0 * radius.max(1.0), 0.0, 0.0)
                )
                .is_none()
            );
        }
    }
}

#[test]
fn a_point_is_on_a_conic_within_a_length_and_in_its_plane() {
    use crate::families::standard::decode::edge_geometry::standard_analytic_curve_angle;
    let angle = |radius: f64, x: f64, z: f64| {
        let circle = cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            radius,
        )
        .expect("valid test circle");
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle));
        standard_analytic_curve_angle(&circle, Point3::new(x, 0.0, z))
    };
    assert_eq!(angle(500.0, 500.4, 0.0), None);
    assert_eq!(angle(0.5, 0.501, 0.0), Some(0.0));
    assert_eq!(angle(5.0, 5.0, 0.1), None);
}

#[test]
fn numerical_seventh_short_witnessed_arc_retains_its_sweep() {
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("valid test circle"),
    ));
    let point = |angle: f64| Point3::new(angle.cos(), angle.sin(), 0.0);
    let range =
        crate::families::standard::decode::edge_geometry::standard_analytic_curve_parameter_range;
    let actual = range(&geometry, point(0.0), point(0.001), Some(point(0.0005)))
        .expect("a witnessed short arc has a parameter range");
    assert_eq!(actual[0], 0.0);
    assert!((actual[1] - 0.001).abs() <= 8.0 * f64::EPSILON * 0.001);
    assert_eq!(
        range(&geometry, point(0.0), point(0.0), Some(point(1.0))),
        Some([0.0, std::f64::consts::TAU])
    );
}

#[test]
fn a_circle_about_the_axis_of_a_torus_passes_its_witness() {
    let torus = cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
        2.0,
    )
    .expect("valid TorusSurface fixture");
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus));
    let latitude = 0.5_f64;
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 1],
        geometry: super::checked_circle(
            Point3::new(0.0, 0.0, 2.0 * latitude.sin()),
            10.0 + 2.0 * latitude.cos(),
        ),
    };
    let point = |angle: f64, latitude: f64| {
        let radius = 10.0 + 2.0 * latitude.cos();
        Point3::new(
            radius * angle.cos(),
            radius * angle.sin(),
            2.0 * latitude.sin(),
        )
    };
    // The stored points lie beside the circle by less than the tolerance of a point.
    for noise in [1e-9, -1e-9] {
        let (pcurve, range) = standard_pcurve_geometry(
            &surface,
            &support,
            point(0.0, latitude + noise),
            point(1.0, latitude - noise),
            FinitePoint3::new(point(4.0, latitude)),
            None,
            &mut crate::nurbs::LaneRefusals::new(),
        )
        .expect("a circle about the axis has a pcurve");
        let PcurveGeometry::Line(line) = pcurve else {
            panic!("a circle about the axis runs at a constant latitude");
        };
        let turned = line.direction().as_raw().u * (range[1] - range[0]);
        assert!(
            (turned - (1.0 - std::f64::consts::TAU)).abs() <= 1e-8,
            "the arc turns by {turned}"
        );
    }
}

#[test]
fn a_closed_ellipse_edge_spans_one_turn_from_its_vertex() {
    use std::f64::consts::{FRAC_PI_2, TAU};

    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
        cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            1.0,
        )
        .expect("valid test ellipse"),
    ));
    let vertex = Point3::new(0.0, 1.0, 0.0);
    let witness = Point3::new(0.0, -1.0, 0.0);
    assert_eq!(
        crate::families::standard::decode::edge_geometry::standard_analytic_curve_parameter_range(
            &geometry,
            vertex,
            vertex,
            Some(witness)
        ),
        Some([FRAC_PI_2, FRAC_PI_2 + TAU])
    );
}

#[test]
fn sphere_section_circle_attaches_one_curve() {
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("catia:test:surface#sphere-0").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("valid sphere"),
        )),
        source_object: None,
    });
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 0],
        geometry: super::checked_circle(Point3::new(0.0, 0.0, 0.6), 0.8),
    };
    let bindings = [(surface_id, false, 0)];
    crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        crate::families::standard::decode::edge_geometry::attach_standard_circles(
            &mut ir,
            &mut AnnotationBuilder::new(),
            &bindings,
            std::slice::from_ref(&support),
            &mut admission,
        )
    })
    .expect("attach standard circles");
    assert_eq!(ir.geometry.curves.len(), 1);
}

#[test]
fn sphere_section_circle_between_two_points_builds_an_edge_curve() {
    let mut ir = CadIr::empty();
    let surface_id = SurfaceId::mint("catia:test:surface#sphere-0").expect("identity grammar");
    ir.geometry.surfaces.push(Surface {
        id: surface_id.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .expect("valid sphere"),
        )),
        source_object: None,
    });
    for (index, position) in [Point3::new(0.8, 0.0, 0.6), Point3::new(0.0, 0.8, 0.6)]
        .into_iter()
        .enumerate()
    {
        ir.geometry.points.push(Point::new(
            PointId::mint(format!("catia:test:point#{index}")).expect("identity grammar"),
            cadmpeg_ir::units::FinitePoint3::new(position).expect("finite point"),
            None,
        ));
    }
    let support = StandardCurveSupport {
        pos: 12,
        tag: 7,
        faces: [0, 0],
        geometry: super::checked_circle(Point3::new(0.0, 0.0, 0.6), 0.8),
    };
    let bindings = [(surface_id.clone(), false, 0)];
    let indices = HashMap::from([(surface_id, 0)]);
    let (curve, _) = crate::test_support::with_service_context(|ctx| {
        let mut admission = crate::families::FamilyEntityAdmission::new(ctx);
        build_standard_edge_curve(
            ctx,
            crate::families::standard::decode::edge_geometry::BuildStandardEdgeCurveInputs {
                ir: &mut ir,
                annotations: &mut AnnotationBuilder::new(),
                bindings: &bindings,
                surface_indices: &indices,
                brep: &[],
                support: &support,
                points: [0, 1],
                face_bounds: &[],
                native_support: None,
                limit_curve: None,
                refusal: &mut crate::nurbs::LaneRefusals::new(),
                admission: &mut admission,
            },
        )
    })
    .expect("build standard edge curve");
    assert!(curve.is_some());
}
