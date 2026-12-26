// SPDX-License-Identifier: Apache-2.0
//! Tests: zero orientation.

use crate::decode::analytic::equations::CarrierEquation;
use crate::decode::analytic::equations::ConeEquation;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::analytic::equations::SphereEquation;
use crate::decode::analytic::equations::TorusEquation;
use crate::decode::analytic::planes::solve_carriers;
use crate::decode::feature_history::axes::full_turn_revolution_carrier_axis;
use crate::decode::operation::RevolutionAxis;
use crate::decode::section::SectionGeometry;
use crate::decode::sketch::geometry::section_arc_geometry;
use crate::decode::sketch_transfer::identity::materialized_saved_section_external_ids;
use crate::decode::surfaces::intersection_candidates::axis_containing_plane_torus_circle_candidates;
use crate::decode::surfaces::intersection_candidates::coaxial_cone_torus_circle_candidates;
use crate::decode::surfaces::intersection_resolve::resolve_curve_candidates;
use crate::decode::surfaces::intersection_resolve::select_unique_curve_candidate;
use crate::decode::sweep::nurbs::interpolation_spline_surface;
use crate::decode::sweep::nurbs::placed_section_nurbs;
use crate::decode::sweep::nurbs::saved_spline_nurbs;
use crate::decode::sweep::nurbs::saved_spline_sketch_geometry;
use crate::decode::sweep::pcurves::revolution_face_sense;
use crate::decode::sweep::pcurves::revolution_profile_boundary_pcurve;
use crate::decode::sweep::pcurves::revolved_brep_surface;
use crate::decode::sweep::pcurves::RevolutionBoundary;
use crate::decode::sweep::surfaces::revolved_nurbs_surface;
use crate::test_support::cylinder_geometry;
use crate::test_support::model_surface;
use crate::test_support::surface_row;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::CurveGeometry::Solved;
use cadmpeg_ir::geometry::SolvedCurveGeometry::Circle;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::PositiveAngle;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

const EPS_COAXIAL_CIRCLE: f64 = 1.0e-12;

const EPS_CONIC_INTERSECTION: f64 = 1.0e-12;

#[test]
fn zero_orientation_arc_runs_clockwise_from_first_endpoint() {
    let segment = crate::feature::definitions::FeatureSegment {
        kind: crate::feature::definitions::FeatureSegmentKind::Arc([1, 2]),
        directions: [None; 3],
        center_id: Some(3),
        arc_orientation: Some(0),
        vertical_horizontal: None,
        radius_ref: Some(4),
        radius2_ref: None,
        external_id: 12,
        body: Vec::new(),
        offset: 40,
    };
    let points = BTreeMap::from([(1, [0.0, -2.0]), (2, [0.0, 2.0]), (3, [0.0, 0.0])]);
    let Some(SectionGeometry::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    }) = section_arc_geometry(&points, &segment)
    else {
        panic!("complete arc");
    };
    assert_eq!(center, cadmpeg_ir::math::Point2::new(0.0, 0.0));
    assert_eq!(
        Length::from(radius),
        Length::new(2.0).expect("finite length fixture")
    );
    assert!((start_angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
    assert!((end_angle.get() - 3.0 * std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
}

#[test]
fn full_turn_axis_reads_source_carrier_after_millimeter_admission() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.rows.push(surface_row(
        31,
        crate::surface::SurfaceKind::Cylinder,
        7,
        31,
    ));
    let mut ir = CadIr::empty();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::new(
        cadmpeg_ir::scalar::PositiveReal::new(25.4),
    );
    crate::decode::with_service_context(|ctx| {
        source_carriers.admit_surface(
            ctx,
            &mut ir,
            model_surface(
                31,
                cylinder_geometry([2.0, 3.0, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0], 1.0),
            ),
        )
    })
    .expect("millimeter admission");
    let Some(SolvedSurfaceGeometry::Cylinder(admitted)) = ir.geometry.surfaces[0].geometry.solved()
    else {
        panic!("admitted cylinder changed family");
    };
    assert_eq!(admitted.origin().get().x, 50.8);
    let full_turn = PositiveAngle::new(std::f64::consts::TAU).expect("full turn");
    let axis =
        { full_turn_revolution_carrier_axis(&scan, &ir, &source_carriers, 7, Some(full_turn)) }
            .expect("axis lookup is admitted");
    assert_eq!(axis.origin.get().x, 2.0);
}

#[test]
fn saved_spline_collocation_interpolates_points_and_endpoint_derivatives() {
    let spline = crate::feature::definitions::FeatureSavedSpline {
        entity_id: Some(7),
        declared_point_count: Some(3),
        interpolation_points: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        interpolation_points_body: Vec::new(),
        endpoint_tangents: Some(crate::feature::definitions::DecodedField {
            value: [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            body: Vec::new(),
        }),
        parameters: Some(crate::feature::definitions::DecodedField {
            value: vec![0.0, 1.0, 2.0],
            body: Vec::new(),
        }),
        offset: 10,
    };
    let nurbs = crate::decode::with_service_context(|ctx| {
        saved_spline_nurbs(ctx, &spline, &mut crate::lane_refusal::LaneRefusals::new())
    })
    .expect("test spline allocation")
    .expect("clamped interpolation spline");
    let admission = cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
    for (parameter, expected) in [(0.0, 0.0), (1.0, 1.0), (2.0, 2.0)] {
        let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(admission, &nurbs, parameter)
            .expect("point on the curve")
            .get();
        assert!(point.distance(Point3::new(expected, 0.0, 0.0)) < 1.0e-12);
    }
    let geometry = Solved(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs));
    for parameter in [0.0, 2.0] {
        let derivative = cadmpeg_ir::eval::decode::curve_tangent(admission, &geometry, parameter)
            .expect("curve derivative")
            .get();
        assert!((derivative - Vector3::new(1.0, 0.0, 0.0)).norm() < 1.0e-12);
    }
    assert!(matches!(
        crate::decode::with_service_context(
            |ctx| saved_spline_sketch_geometry(
                ctx, &spline, &mut crate::lane_refusal::LaneRefusals::new()
            )
        ) .expect("test spline allocation"),
        Some(SectionGeometry::Nurbs { curve }) if curve.degree() == 3
    ));
    let definition = crate::feature::definitions::FeatureDefinition {
        identity: crate::feature::definitions::DefinitionIdentity::Parsed {
            schema_id: std::num::NonZeroU32::new(917),
            owner_feature_id: Some(40),
        },
        body: Vec::new(),
        parameter_frames: Vec::new(),
        outlines: Vec::new(),
        variables: None,
        segments: Some(crate::feature::definitions::FeatureSegmentTable {
            declared_count: 1,
            has_elided_prototype: false,
            entity_ref: None,
            rows: (vec![crate::feature::definitions::FeatureOpaqueSegment {
                kind: 25,
                directions: [None; 3],
                point_ids: [Some(1), Some(2)],
                center_id: None,
                arc_orientation: None,
                vertical_horizontal: None,
                radius_ref: None,
                radius2_ref: None,
                external_id: 42,
                body: Vec::new(),
                offset: 20,
            }])
            .into_iter()
            .map(crate::feature::segment_rows::SegmentRow::Opaque)
            .collect(),
            offset: 20,
        }),
        trim_entities: None,
        trim_vertices: None,
        order_table: Some(crate::feature::definitions::FeatureOrderTable {
            offset: 30,
            ..crate::test_support::order_table(vec![crate::feature::definitions::FeatureOrderRow {
                external_id: 42,
                internal_id: 7,
                bitmask: 0,
                offset: 30,
            }])
        }),
        section_3d: None,
        dimensions: None,
        relations: None,
        saved_section: Some(crate::feature::definitions::FeatureSavedSection {
            entities: vec![crate::feature::definitions::FeatureSavedEntity::Spline(
                spline.clone(),
            )],
            offset: 40,
        }),
        offset: 1,
    };
    assert_eq!(
        crate::decode::with_service_context(|ctx| materialized_saved_section_external_ids(
            ctx,
            &definition,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation"),
        BTreeSet::from([42])
    );

    let mut incomplete = spline;
    incomplete.declared_point_count = Some(4);
    assert!(
        crate::decode::with_service_context(|ctx| saved_spline_nurbs(
            ctx,
            &incomplete,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation")
        .is_none()
    );
    assert!(
        crate::decode::with_service_context(|ctx| saved_spline_sketch_geometry(
            ctx,
            &incomplete,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation")
        .is_none()
    );

    let mut duplicate_saved_id = definition.clone();
    duplicate_saved_id
        .saved_section
        .as_mut()
        .expect("saved section")
        .entities
        .push(crate::feature::definitions::FeatureSavedEntity::Spline(
            incomplete,
        ));
    assert!(
        crate::decode::with_service_context(|ctx| materialized_saved_section_external_ids(
            ctx,
            &duplicate_saved_id,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation")
        .is_empty()
    );

    let mut ambiguous_external_id = definition;
    let duplicate_opaque = ambiguous_external_id
        .segments
        .as_ref()
        .expect("segments")
        .rows
        .opaque()
        .cloned()
        .collect::<Vec<_>>()[0]
        .clone();
    ambiguous_external_id
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Opaque(
            duplicate_opaque,
        ));
    ambiguous_external_id
        .segments
        .as_mut()
        .expect("segments")
        .declared_count = 2;
    assert!(
        crate::decode::with_service_context(|ctx| materialized_saved_section_external_ids(
            ctx,
            &ambiguous_external_id,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation")
        .is_empty()
    );

    let mut incomplete_segment_table = ambiguous_external_id;
    incomplete_segment_table
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_opaque(Vec::pop);
    assert_eq!(
        crate::decode::with_service_context(|ctx| materialized_saved_section_external_ids(
            ctx,
            &incomplete_segment_table,
            &mut crate::lane_refusal::LaneRefusals::new()
        ))
        .expect("test spline allocation"),
        BTreeSet::from([42])
    );
}

#[test]
fn a_long_saved_spline_interpolates_its_points() {
    const POINTS: u32 = 1100;
    let spline = crate::feature::definitions::FeatureSavedSpline {
        entity_id: Some(7),
        declared_point_count: Some(POINTS),
        interpolation_points: (0..POINTS).map(|i| [f64::from(i), 0.0, 0.0]).collect(),
        interpolation_points_body: Vec::new(),
        endpoint_tangents: Some(crate::feature::definitions::DecodedField {
            value: [[1.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
            body: Vec::new(),
        }),
        parameters: Some(crate::feature::definitions::DecodedField {
            value: (0..POINTS).map(f64::from).collect(),
            body: Vec::new(),
        }),
        offset: 10,
    };
    let nurbs = crate::decode::with_service_context(|ctx| {
        saved_spline_nurbs(ctx, &spline, &mut crate::lane_refusal::LaneRefusals::new())
    })
    .expect("test spline allocation")
    .expect("clamped interpolation spline");
    for parameter in [0.0, 0.5, 549.0, 1098.75, 1099.0] {
        let point = cadmpeg_ir::eval::decode::nurbs_curve_point_at(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            parameter,
        )
        .expect("point on the curve")
        .get();
        assert!(point.distance(Point3::new(parameter, 0.0, 0.0)) < 1.0e-9);
    }
}

#[test]
fn a_large_interpolation_grid_interpolates_its_points() {
    const SIDE: u8 = 100;
    let parameters: Vec<f64> = (0..SIDE).map(f64::from).collect();
    let points = (0..SIDE)
        .flat_map(|u| (0..SIDE).map(move |v| [f64::from(u), f64::from(v), 0.0]))
        .collect();
    let boundary = |derivative| [derivative].repeat(2 * usize::from(SIDE));
    let grid = crate::interpolation_grid::InterpolationGrid::try_new(
        points,
        parameters.clone(),
        parameters,
        boundary([1.0, 0.0, 0.0]),
        boundary([0.0, 1.0, 0.0]),
        [[0.0; 3]; 4],
    )
    .expect("grid work admission")
    .expect("complete interpolation grid");
    let nurbs = crate::decode::with_service_context(|ctx| {
        interpolation_spline_surface(
            ctx,
            &grid,
            &"interpolation grid fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
    })
    .expect("test spline allocation")
    .expect("bicubic tensor-product surface");
    for (u, v) in [(0.0, 0.0), (37.5, 62.25), (99.0, 50.0), (99.0, 99.0)] {
        let point = cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &nurbs,
            u,
            v,
        )
        .expect("point on the surface")
        .get();
        assert!(point.distance(Point3::new(u, v, 0.0)) < 1.0e-9);
    }
}

#[test]
fn tensor_product_collocation_preserves_position_and_derivative_order() {
    let points = [
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 2.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 3.0],
    ];
    let du = [1.0, 0.0, 1.0];
    let dv = [0.0, 1.0, 2.0];
    let zero = [0.0; 3];
    let grid = {
        crate::interpolation_grid::InterpolationGrid::try_new(
            points.to_vec(),
            vec![0.0, 1.0],
            vec![0.0, 1.0],
            vec![du, du, du, du],
            vec![dv, dv, dv, dv],
            [zero, zero, zero, zero],
        )
    }
    .expect("grid work admission")
    .expect("complete interpolation grid");
    let nurbs = crate::decode::with_service_context(|ctx| {
        interpolation_spline_surface(
            ctx,
            &grid,
            &"interpolation grid fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
    })
    .expect("test spline allocation")
    .expect("bicubic tensor-product surface");

    assert_eq!((nurbs.u_count(), nurbs.v_count()), (4, 4));
    assert_eq!(
        nurbs.u_knots().as_slice(),
        [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(nurbs.v_knots(), nurbs.u_knots());
    for u in 0..4 {
        for v in 0..4 {
            let point = &nurbs.poles().into_iter().nth(u * 4 + v).expect("pole");
            let expected_u = cadmpeg_core::convert::f64_from_index(u)
                .expect("fixture index is exact in f64")
                / 3.0;
            let expected_v = cadmpeg_core::convert::f64_from_index(v)
                .expect("fixture index is exact in f64")
                / 3.0;
            assert!((point.x - expected_u).abs() < 1.0e-12);
            assert!((point.y - expected_v).abs() < 1.0e-12);
            assert!((point.z - expected_u - 2.0 * expected_v).abs() < 1.0e-12);
        }
    }
}

#[test]
fn mixed_corner_derivatives_follow_the_point_grid_order() {
    let zero = [0.0; 3];
    let corner = |u: usize, v: usize| {
        let mut mixed = [zero; 4];
        mixed[u * 2 + v] = [0.0, 0.0, 9.0];
        let grid = crate::interpolation_grid::InterpolationGrid::try_new(
            vec![zero; 4],
            vec![0.0, 1.0],
            vec![0.0, 1.0],
            vec![zero; 4],
            vec![zero; 4],
            mixed,
        )
        .expect("grid work admission")
        .expect("complete interpolation grid");
        crate::decode::with_service_context(|ctx| {
            interpolation_spline_surface(
                ctx,
                &grid,
                &"mixed corner fixture",
                &mut crate::lane_refusal::LaneRefusals::new(),
            )
        })
        .expect("test spline allocation")
        .expect("bicubic surface")
    };
    for (u, v) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let nurbs = corner(u, v);
        for i in 0..4 {
            for j in 0..4 {
                let pole = nurbs.pole(i, j).expect("bicubic pole");
                let nonzero = (i, j) == (1 + u, 1 + v);
                assert_eq!(
                    pole.z.abs() > 1.0e-9,
                    nonzero,
                    "corner {u} {v}, pole {i} {j}"
                );
            }
        }
    }
}

#[test]
fn nonplanar_saved_spline_places_as_model_curve() {
    let transform = crate::placement::FeatureSectionTransform::new(
        917,
        Some(40),
        [10.0, 20.0, 30.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        5,
    )
    .expect("valid section frame");
    let local = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0, 2.0, 3.0), Point3::new(4.0, 5.0, 6.0)],
        None,
        false,
    )
    .expect("valid local NURBS");

    let placed = placed_section_nurbs(&transform, &local).expect("finite placed NURBS");

    assert_eq!(placed.control_points()[0], Point3::new(11.0, 17.0, 32.0));
    assert_eq!(placed.control_points()[1], Point3::new(14.0, 14.0, 35.0));
}

#[test]
fn full_revolution_uses_exact_quadratic_circle_poles() {
    let directrix = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(2.0, 0.0, 0.0), Point3::new(2.0, 0.0, 1.0)],
        None,
        false,
    )
    .expect("valid revolution directrix");
    let surface = revolved_nurbs_surface(
        &directrix,
        &RevolutionAxis {
            origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("finite point fixture"),
            direction: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0))
                .expect("valid direction fixture"),
        },
        &"revolution directrix fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("revolution surface");

    assert_eq!((surface.u_count(), surface.v_count()), (2, 9));
    assert_eq!(
        surface.poles().into_iter().next().expect("pole"),
        Point3::new(2.0, 0.0, 0.0)
    );
    assert_eq!(
        surface.poles().into_iter().nth(1).expect("pole"),
        Point3::new(2.0, 2.0, 0.0)
    );
    assert_eq!(
        surface.poles().into_iter().nth(2).expect("pole"),
        Point3::new(0.0, 2.0, 0.0)
    );
    assert_eq!(
        surface.poles().into_iter().nth(8).expect("pole"),
        surface.poles().into_iter().next().expect("pole")
    );
    assert_eq!(
        surface.pole_weights().expect("rational weights")[1].get(),
        std::f64::consts::FRAC_1_SQRT_2
    );
}

#[test]
fn revolved_spline_profile_preserves_intrinsic_surface_domain_and_boundary_sense() {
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
        origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        direction: cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    };
    let spline = SectionGeometry::Nurbs {
        curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![2.0, 2.0, 2.0, 3.0, 5.0, 5.0, 5.0],
            vec![
                Point2::new(2.0, 0.0),
                Point2::new(3.0, 0.75),
                Point2::new(3.0, 1.25),
                Point2::new(2.0, 2.0),
            ],
            Some(vec![1.0, 0.75, 0.75, 1.0]),
            false,
        )
        .unwrap(),
    };
    let segment = crate::decode::with_service_context(|ctx| {
        crate::decode::sweep::profiles::ProfileEntity::new(ctx, spline.clone(), false)
    })
    .expect("construct the profile entity")
    .expect("valid profile entity");
    let surface = revolved_brep_surface(
        &transform,
        &spline,
        false,
        &axis,
        &"revolved spline fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("revolved spline surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) = &surface else {
        panic!("spline revolution must retain a NURBS surface");
    };

    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 2));
    assert_eq!((surface.u_count(), surface.v_count()), (4, 9));
    assert_eq!(
        surface.u_knots().as_slice(),
        [2.0, 2.0, 2.0, 3.0, 5.0, 5.0, 5.0]
    );
    assert_eq!(
        surface.poles().into_iter().next().unwrap(),
        Point3::new(2.0, 0.0, 0.0)
    );
    assert_eq!(
        surface.poles().into_iter().nth(1).unwrap(),
        Point3::new(2.0, 0.0, -2.0)
    );
    assert_eq!(
        surface.poles().into_iter().nth(9).unwrap(),
        Point3::new(3.0, 0.75, 0.0)
    );
    assert_eq!(
        surface.pole_weights().expect("rational surface weights")[10].get(),
        0.75 * std::f64::consts::FRAC_1_SQRT_2
    );

    let mut start_refusal = crate::lane_refusal::LaneRefusals::new();
    let mut start_diagnostics = crate::lane_refusal::LaneRefusalContext::new(
        &"revolution boundary fixture start",
        &mut start_refusal,
    );
    let start_pcurve = revolution_profile_boundary_pcurve(
        &transform,
        &segment,
        &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        &axis,
        (segment.start(), RevolutionBoundary::Start),
        &mut start_diagnostics,
    )
    .expect("compute the revolution profile boundary pcurve")
    .expect("start boundary pcurve");
    let mut end_refusal = crate::lane_refusal::LaneRefusals::new();
    let mut end_diagnostics = crate::lane_refusal::LaneRefusalContext::new(
        &"revolution boundary fixture end",
        &mut end_refusal,
    );
    let end_pcurve = revolution_profile_boundary_pcurve(
        &transform,
        &segment,
        &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
        &axis,
        (segment.end(), RevolutionBoundary::End),
        &mut end_diagnostics,
    )
    .expect("compute the revolution profile boundary pcurve")
    .expect("end boundary pcurve");
    for (pcurve, expected_u) in [(start_pcurve, 2.0), (end_pcurve, 5.0)] {
        assert_eq!(
            cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve,
                0.0
            )
            .expect("pcurve start"),
            cadmpeg_ir::math::Point2::new(expected_u, 0.0)
        );
        assert_eq!(
            cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                &pcurve,
                1.0
            )
            .expect("pcurve end"),
            cadmpeg_ir::math::Point2::new(expected_u, std::f64::consts::TAU)
        );
    }

    let forward_sense = crate::decode::with_service_context(|ctx| {
        revolution_face_sense(
            ctx,
            &transform,
            &segment,
            &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
            &axis,
            1.0,
            (
                &"revolution face sense fixture forward",
                &mut crate::lane_refusal::LaneRefusals::new(),
            ),
        )
    })
    .expect("compute the revolution face sense")
    .expect("forward face sense");
    let reverse_sense = crate::decode::with_service_context(|ctx| {
        revolution_face_sense(
            ctx,
            &transform,
            &segment,
            &SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.clone())),
            &axis,
            -1.0,
            (
                &"revolution face sense fixture reverse",
                &mut crate::lane_refusal::LaneRefusals::new(),
            ),
        )
    })
    .expect("compute the revolution face sense")
    .expect("reverse face sense");
    assert_ne!(forward_sense, reverse_sense);

    let reversed = revolved_brep_surface(
        &transform,
        &spline,
        true,
        &axis,
        &"reversed revolved spline fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("reversed revolved spline surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(reversed)) = reversed else {
        panic!("reversed spline revolution must retain a NURBS surface");
    };
    assert_eq!(
        reversed.u_knots().as_slice(),
        [2.0, 2.0, 2.0, 4.0, 5.0, 5.0, 5.0]
    );
    assert_eq!(
        reversed.poles().into_iter().next().unwrap(),
        Point3::new(2.0, 2.0, 0.0)
    );
}

#[test]
fn carrier_solver_accepts_two_carrier_tangent_vertices() {
    let plane = CarrierEquation::Plane(PlaneEquation {
        origin: [0.0, 0.0, 2.0],
        normal: [0.0, 0.0, 1.0],
    });
    let sphere = CarrierEquation::Sphere(SphereEquation {
        center: [0.0, 0.0, 0.0],
        ref_direction: [1.0, 0.0, 0.0],
        radius: 2.0,
    });
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_carriers(ctx, &[plane, sphere]))
            .expect("test carrier solve"),
        Some([0.0, 0.0, 2.0])
    );

    let second_sphere = CarrierEquation::Sphere(SphereEquation {
        center: [5.0, 0.0, 0.0],
        ref_direction: [0.0, 1.0, 0.0],
        radius: 3.0,
    });
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_carriers(ctx, &[sphere, second_sphere]))
            .expect("test carrier solve"),
        Some([2.0, 0.0, 0.0])
    );

    let secant = CarrierEquation::Sphere(SphereEquation {
        center: [3.0, 0.0, 0.0],
        ref_direction: [0.0, 1.0, 0.0],
        radius: 2.0,
    });
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_carriers(ctx, &[sphere, secant]))
            .expect("test carrier solve"),
        None
    );
}

#[test]
fn coaxial_cone_torus_components_support_edges_and_vertices() {
    let cone = CarrierEquation::Cone(
        ConeEquation::new(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            2.0,
            1.0,
            std::f64::consts::FRAC_PI_4,
        )
        .expect("valid test cone"),
    );
    let secant_torus = CarrierEquation::Torus(TorusEquation {
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        ref_direction: [1.0, 0.0, 0.0],
        major_radius: 3.0,
        minor_radius: 2.0,
    });
    let candidates = coaxial_cone_torus_circle_candidates(cone, secant_torus);
    assert_eq!(candidates.len(), 2);
    assert!(resolve_curve_candidates(
        coaxial_cone_torus_circle_candidates(cone, secant_torus),
        None,
    )
    .is_none());
    let upper_parameter = f64::midpoint(1.0, 7.0_f64.sqrt());
    let upper_radius = 2.0 + upper_parameter;
    assert!(matches!(select_unique_curve_candidate(
            candidates,
            [
                [upper_radius, 0.0, upper_parameter],
                [0.0, upper_radius, upper_parameter],
            ],
        ), Some((Solved(Circle(circle_curve)), "coaxial_cone_torus_circle"))
                if {
                    let center = circle_curve.center().get();
    let radius = circle_curve.radius().get();
                    (center.z - upper_parameter).abs() < EPS_COAXIAL_CIRCLE
                        && (radius - upper_radius).abs() < EPS_COAXIAL_CIRCLE
                }));
    let tangent_plane = CarrierEquation::Plane(PlaneEquation {
        origin: [3.0 + 7.0_f64.sqrt(), 0.0, 0.0],
        normal: [1.0, 0.0, 1.0],
    });
    let vertex = crate::decode::with_service_context(|ctx| {
        solve_carriers(ctx, &[cone, secant_torus, tangent_plane])
    })
    .expect("test carrier solve")
    .expect("unique cone-torus circle tangent");
    assert!((vertex[0] - upper_radius).abs() < 1.0e-12);
    assert!(vertex[1].abs() < 1.0e-12);
    assert!((vertex[2] - upper_parameter).abs() < 1.0e-12);

    let tangent_torus = CarrierEquation::Torus(TorusEquation {
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        ref_direction: [1.0, 0.0, 0.0],
        major_radius: 5.0,
        minor_radius: 3.0 / 2.0_f64.sqrt(),
    });
    let tangent_candidates = coaxial_cone_torus_circle_candidates(cone, tangent_torus);
    assert!(
        matches!(tangent_candidates.as_slice(), [(Solved(Circle(circle_curve)), "coaxial_cone_torus_circle")]
                if {
                    let center = circle_curve.center().get();
        let radius = circle_curve.radius().get();
                    (center.z - 1.5).abs() < EPS_CONIC_INTERSECTION && (radius - 3.5).abs() < EPS_CONIC_INTERSECTION
                })
    );
    assert!(
        matches!(resolve_curve_candidates(tangent_candidates, None), Some((Solved(Circle(circle_curve)), "coaxial_cone_torus_circle"))
                if {
                    let center = circle_curve.center().get();
        let radius = circle_curve.radius().get();
                    (center.z - 1.5).abs() < EPS_COAXIAL_CIRCLE && (radius - 3.5).abs() < EPS_COAXIAL_CIRCLE
                })
    );
    assert!(resolve_curve_candidates(
        coaxial_cone_torus_circle_candidates(cone, tangent_torus),
        Some([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]]),
    )
    .is_none());
    let shifted_torus = CarrierEquation::Torus(TorusEquation {
        center: [1.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        ref_direction: [1.0, 0.0, 0.0],
        major_radius: 3.0,
        minor_radius: 2.0,
    });
    assert!(coaxial_cone_torus_circle_candidates(cone, shifted_torus).is_empty());
}

#[test]
fn axis_containing_plane_torus_components_support_edges_and_vertices() {
    let plane = CarrierEquation::Plane(PlaneEquation {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 1.0, 0.0],
    });
    let torus = CarrierEquation::Torus(TorusEquation {
        center: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        ref_direction: [1.0, 0.0, 0.0],
        major_radius: 3.0,
        minor_radius: 1.0,
    });
    let candidates = axis_containing_plane_torus_circle_candidates(plane, torus);
    assert_eq!(candidates.len(), 2);
    assert!(resolve_curve_candidates(candidates.clone(), None).is_none());
    assert!(
        matches!(select_unique_curve_candidate(candidates, [[4.0, 0.0, 0.0], [3.0, 0.0, 1.0]]), Some((
                    Solved(Circle(circle_curve)),
                    "axis_containing_plane_torus_meridian_circle",
                )) if {
                    let center = circle_curve.center().get();
        let radius = circle_curve.radius().get();
                    (center.x - 3.0).abs() < EPS_CONIC_INTERSECTION
                        && center.y.abs() < EPS_CONIC_INTERSECTION
                        && center.z.abs() < EPS_CONIC_INTERSECTION
                        && (radius - 1.0).abs() < EPS_CONIC_INTERSECTION
                })
    );

    let tangent_plane = CarrierEquation::Plane(PlaneEquation {
        origin: [4.0, 0.0, 0.0],
        normal: [1.0, 0.0, 0.0],
    });
    assert_eq!(
        crate::decode::with_service_context(|ctx| solve_carriers(
            ctx,
            &[plane, torus, tangent_plane]
        ))
        .expect("test carrier solve"),
        Some([4.0, 0.0, 0.0])
    );

    let offset_plane = CarrierEquation::Plane(PlaneEquation {
        origin: [0.0, 0.5, 0.0],
        normal: [0.0, 1.0, 0.0],
    });
    assert!(axis_containing_plane_torus_circle_candidates(offset_plane, torus).is_empty());
}

mod nurbs_boundaries;

mod loop_containment;
