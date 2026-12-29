// SPDX-License-Identifier: Apache-2.0
//! Tests: numbered intersect.

use crate::decode::feature_history::selections::feature_edge_selection;
use crate::decode::holes::placement::cylinder_from_complementary_outline_bounds;
use crate::decode::operation::RevolutionAxis;
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::axis::SectionAxis;
use crate::decode::sketch::equations_coordinate::solve_section_coordinate_equations;
use crate::decode::sketch::equations_coordinate::solve_unsigned_dimension_coordinates;
use crate::decode::sketch::equations_coordinate::SectionCoordinateEquation;
use crate::decode::sketch::equations_coordinate::SectionEquationFixture;
use crate::decode::surfaces::fc05_model_frame;
use crate::decode::sweep::surfaces::extruded_section_line;
use crate::decode::sweep::surfaces::revolved_section_circle;
use crate::decode::sweep::surfaces::revolved_section_surface;
use crate::vecmath::normalize;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

const EPS_REVOLUTION_CONE_ANGLE: f64 = 1.0e-12;

#[test]
fn section_coordinate_system_solves_coupled_equations_and_withholds_derivations_on_conflict() {
    let mut sum = SectionCoordinateEquation::default();
    SectionEquationFixture::add_point(&mut sum, 1, SectionAxis::U, 1.0);
    SectionEquationFixture::add_point(&mut sum, 2, SectionAxis::U, 1.0);
    sum.rhs = 10.0;
    let mut difference = SectionCoordinateEquation::default();
    SectionEquationFixture::add_point(&mut difference, 1, SectionAxis::U, 1.0);
    SectionEquationFixture::add_point(&mut difference, 2, SectionAxis::U, -1.0);
    difference.rhs = 2.0;
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_section_coordinate_equations(
            ctx,
            &[
                sum,
                difference,
                SectionEquationFixture::point_value(1, SectionAxis::V, 3.0),
                SectionEquationFixture::point_value(2, SectionAxis::V, 4.0),
            ],
            &BTreeMap::new(),
        ))
        .expect("test section solve"),
        BTreeMap::from([(1, [Some(6.0), Some(3.0)]), (2, [Some(4.0), Some(4.0)]),])
    );

    let stored = BTreeMap::from([((1, SectionAxis::U), 1.0), ((1, SectionAxis::V), 3.0)]);
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_section_coordinate_equations(
            ctx,
            &[
                SectionEquationFixture::point_value(1, SectionAxis::U, 1.0),
                SectionEquationFixture::point_value(1, SectionAxis::U, 2.0),
                SectionEquationFixture::point_value(1, SectionAxis::V, 3.0),
            ],
            &stored,
        ))
        .expect("test section solve"),
        BTreeMap::from([(1, [Some(1.0), Some(3.0)])])
    );
    let stored = BTreeMap::from([
        ((1, SectionAxis::U), 1.0),
        ((1, SectionAxis::V), 3.0),
        ((2, SectionAxis::U), 2.0),
        ((2, SectionAxis::V), 4.0),
    ]);
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_section_coordinate_equations(
            ctx,
            &[
                SectionEquationFixture::point_value(1, SectionAxis::U, 1.0),
                SectionEquationFixture::point_value(1, SectionAxis::V, 3.0),
                SectionEquationFixture::point_value(2, SectionAxis::U, 2.0),
                SectionEquationFixture::point_value(2, SectionAxis::V, 4.0),
                SectionEquationFixture::point_difference(1, 3, SectionAxis::U, 0.0),
                SectionEquationFixture::point_difference(2, 3, SectionAxis::U, 0.0),
                SectionEquationFixture::point_value(3, SectionAxis::V, 5.0),
            ],
            &stored,
        ))
        .expect("test section solve"),
        BTreeMap::from([
            (1, [Some(1.0), Some(3.0)]),
            (2, [Some(2.0), Some(4.0)]),
            (3, [None, Some(5.0)]),
        ])
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_section_coordinate_equations(
            ctx,
            &[
                SectionEquationFixture::point_value(3, SectionAxis::U, 1.0e12),
                SectionEquationFixture::point_value(3, SectionAxis::V, -1.0e12),
            ],
            &BTreeMap::new(),
        ))
        .expect("test section solve"),
        BTreeMap::from([(3, [Some(1.0e12), Some(-1.0e12)])])
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_section_coordinate_equations(
            ctx,
            &[SectionEquationFixture::point_value(4, SectionAxis::U, 7.0)],
            &BTreeMap::new(),
        ))
        .expect("test section solve"),
        BTreeMap::from([(4, [Some(7.0), None])])
    );
}

#[test]
fn unsigned_dimension_signs_are_reconciled_only_when_unique() {
    let equations = [
        SectionEquationFixture::point_value(1, SectionAxis::U, 0.0),
        SectionEquationFixture::point_value(2, SectionAxis::U, 10.0),
    ];
    let stored = BTreeMap::from([((1, SectionAxis::U), 0.0), ((2, SectionAxis::U), 10.0)]);
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_unsigned_dimension_coordinates(
            ctx,
            &equations,
            &stored,
            &[(1, 3, SectionAxis::U, 3.0), (3, 2, SectionAxis::U, 7.0)],
            &mut Vec::new(),
        ))
        .expect("test section solve"),
        BTreeMap::from([((3, SectionAxis::U), 3.0)])
    );
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_unsigned_dimension_coordinates(
            ctx,
            &[SectionEquationFixture::point_value(1, SectionAxis::U, 0.0)],
            &BTreeMap::from([((1, SectionAxis::U), 0.0)]),
            &[(1, 2, SectionAxis::U, 3.0)],
            &mut Vec::new(),
        ))
        .expect("test section solve"),
        BTreeMap::new()
    );
}

#[test]
fn normalization_rejects_overflowed_finite_vectors() {
    assert_eq!(normalize([f64::MAX, f64::MAX, 0.0]), None);
    assert_eq!(normalize([3.0, 4.0, 0.0]), Some([0.6, 0.8, 0.0]));
}

#[test]
fn conflicting_named_edge_rows_refuse_the_edges_of_a_legacy_round() {
    let edges = |scan: &_| {
        feature_edge_selection(scan, &CadIr::empty(), 10, None).expect("compute the edge selection")
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.features
        .legacy_rounds
        .push(crate::legacy_feature::LegacyRoundFeature {
            feature_id: 10,
            radius: crate::feature::dimensions::RoundDimensionRadius::NotPresent,
            edge_ids: Some(vec![45]),
            offset: 0,
        });
    assert!(edges(&scan).is_some());
    for (offset, id) in [45, 46].into_iter().enumerate() {
        scan.features
            .affected_ids
            .push(crate::feature::rows::FeatureAffectedIds {
                feature_id: 10,
                kind: crate::feature::rows::AffectedIdKind::Edges,
                ids: vec![id],
                offset,
            });
    }
    assert_eq!(edges(&scan), None);
}

#[test]
fn complementary_split_outlines_establish_a_cylinder_carrier() {
    let bounds = [
        [[-0.3125, 1.3125], [0.3125, 1.625]],
        [[-0.3125, 1.625], [0.3125, 1.9375]],
    ];
    let plane = SurfaceGeometry::Solved(crate::test_support::plane_geometry(
        [0.0, 0.0, -1.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
    ));
    assert_eq!(
        cylinder_from_complementary_outline_bounds(&plane, bounds),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(0.0, 1.625, -1.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                0.3125
            )
            .expect("valid CylinderSurface fixture")
        )))
    );
}

#[test]
fn fc05_row_frame_maps_cyclically_onto_each_model_axis() {
    let center = [11.0, 13.0];
    let reference = [0.6, 0.8];
    assert_eq!(
        fc05_model_frame(
            crate::axis::Axis::X,
            17.0,
            center,
            reference,
            crate::axis::Sign::Negative,
        ),
        ([17.0, 13.0, 11.0], [-1.0, 0.0, 0.0], [0.0, 0.8, 0.6])
    );
    assert_eq!(
        fc05_model_frame(
            crate::axis::Axis::Y,
            17.0,
            center,
            reference,
            crate::axis::Sign::Negative,
        ),
        ([11.0, 17.0, 13.0], [0.0, -1.0, 0.0], [0.6, 0.0, 0.8])
    );
    assert_eq!(
        fc05_model_frame(
            crate::axis::Axis::Z,
            17.0,
            center,
            reference,
            crate::axis::Sign::Negative,
        ),
        ([13.0, 11.0, 17.0], [0.0, 0.0, -1.0], [0.8, 0.6, 0.0])
    );
}

#[test]
fn full_turn_section_carriers_classify_analytic_revolution_surfaces() {
    let transform = crate::placement::FeatureSectionTransform::new(
        1,
        Some(2),
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0,
    )
    .expect("valid section frame");
    let axis = RevolutionAxis {
        origin: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .expect("finite point fixture"),
        direction: cadmpeg_ir::scalar::NonzeroVector3::new(Vector3::new(0.0, 1.0, 0.0))
            .expect("valid direction fixture"),
    };
    let line = |start: [f64; 2], end: [f64; 2]| {
        SectionGeometry::line(
            cadmpeg_ir::math::Point2::new(start[0], start[1]),
            cadmpeg_ir::math::Point2::new(end[0], end[1]),
        )
        .expect("valid test fixture")
    };

    assert!(matches!(
        revolved_section_circle(&transform, [2.0, 3.0], &axis).map(
            |circle| CurveGeometry::try_from(circle).expect("valid revolved circle")
        ),
        Some(CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)))
            if {
                let center = circle_curve.center().get();
    let axis = circle_curve.frame().axis().as_raw();
    let ref_direction = circle_curve.frame().reference().as_raw();
    let radius = circle_curve.radius().get();
                center == Point3::new(0.0, 3.0, 0.0)
                    && *axis == Vector3::new(0.0, 1.0, 0.0)
                    && *ref_direction == Vector3::new(1.0, 0.0, 0.0)
                    && radius == 2.0
            }));
    assert!(revolved_section_circle(&transform, [0.0, 3.0], &axis).is_none());
    assert!(
        matches!(extruded_section_line(&transform, [2.0, 3.0]), Some(CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)))
                if {
                    let origin = line_curve.origin().get();
        let direction = *line_curve.direction().as_raw();
                    origin == Point3::new(2.0, 3.0, 0.0) && direction == Vector3::new(0.0, 0.0, 1.0)
                })
    );

    assert!(matches!(
        revolved_section_surface(&transform, &line([2.0, 0.0], [2.0, 4.0]), &axis),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface)))
    if {
        let radius = cylinder_surface.radius().get();
        radius == 2.0
    }));
    assert!(matches!(
        revolved_section_surface(&transform, &line([0.0, 3.0], [4.0, 3.0]), &axis),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)))
    if {
        let origin = plane_surface.origin();
        origin.y == 3.0
    }));
    assert!(matches!(
        revolved_section_surface(&transform, &line([2.0, 0.0], [4.0, 2.0]), &axis),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)))
            if {
                let radius = cone_surface.radius().get();
    let half_angle = cone_surface.half_angle().get();
                radius == 2.0 && (half_angle - std::f64::consts::FRAC_PI_4).abs() < EPS_REVOLUTION_CONE_ANGLE
            }));
    assert!(matches!(
        revolved_section_surface(&transform, &line([4.0, 0.0], [2.0, 2.0]), &axis),
        Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface)))
            if {
                let axis = cone_surface.frame().axis().as_raw();
    let radius = cone_surface.radius().get();
    let half_angle = cone_surface.half_angle().get();
                axis.y == -1.0
                    && radius == 4.0
                    && (half_angle - std::f64::consts::FRAC_PI_4).abs() < EPS_REVOLUTION_CONE_ANGLE
            }));
    let centered_arc = SectionGeometry::arc(
        cadmpeg_ir::math::Point2::new(0.0, 3.0),
        Length::new(2.0).expect("finite length fixture"),
        Angle::new(0.0).expect("finite angle fixture"),
        Angle::new(std::f64::consts::PI).expect("finite angle fixture"),
    )
    .expect("valid sketch fixture");
    assert!(
        matches!(revolved_section_surface(&transform, &centered_arc, &axis), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere_surface)))
        if {
            let radius = sphere_surface.radius().get();
            radius == 2.0
        })
    );
    let offset_arc = SectionGeometry::arc(
        cadmpeg_ir::math::Point2::new(5.0, 3.0),
        Length::new(2.0).expect("finite length fixture"),
        Angle::new(0.0).expect("finite angle fixture"),
        Angle::new(std::f64::consts::PI).expect("finite angle fixture"),
    )
    .expect("valid sketch fixture");
    assert!(
        matches!(revolved_section_surface(&transform, &offset_arc, &axis), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)))
                if {
                    let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
                    major_radius == 5.0 && minor_radius == 2.0
                })
    );
    let offset_circle = SectionGeometry::circle(
        Point2::new(5.0, 3.0),
        Length::new(2.0).expect("finite length fixture"),
    )
    .expect("valid sketch fixture");
    assert!(
        matches!(revolved_section_surface(&transform, &offset_circle, &axis), Some(SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus_surface)))
                if {
                    let major_radius = torus_surface.major_radius().get();
        let minor_radius = torus_surface.minor_radius().get();
                    major_radius == 5.0 && minor_radius == 2.0
                })
    );
}

mod tabulated_cylinders;
