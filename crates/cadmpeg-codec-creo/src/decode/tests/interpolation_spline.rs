// SPDX-License-Identifier: Apache-2.0
//! Tests: interpolation spline.

use super::service_schema_operation;
use crate::decode::analytic::equations::PlaneEquation;
use crate::decode::feature_history::knit::thicken_plane_offset;
use crate::decode::holes::placement::ExtrusionSpan;
use crate::decode::holes::sweep::extrusion_extent_and_direction;
use crate::decode::operation::CoordinateFrame;
use crate::decode::operation::ExtrudeExtent;
use crate::decode::operation::Operation;
use crate::decode::operation::ThickenSide;
use crate::decode::section::test_support::carriers;
use crate::decode::section::test_support::entity;
use crate::decode::section::test_support::forward;
use crate::decode::section::test_support::section;
use crate::decode::section::SectionGeometry;
use crate::decode::sweep::nurbs::extrusion_brep_side_surface;
use crate::decode::sweep::profiles::arcs_intersect;
use crate::decode::sweep::profiles::extrusion_cap_pcurve;
use crate::decode::sweep::profiles::extrusion_side_uvs;
use crate::decode::sweep::profiles::line_arc_intersect;
use crate::decode::sweep::profiles::ordered_extrusion_profiles;
use crate::decode::sweep::profiles::profile_segments_intersect;
use crate::decode::sweep::profiles::profile_strictly_contains_each;
use crate::decode::sweep::profiles::resolved_sketch_profiles;
use crate::decode::sweep::profiles::ExtrusionProfile;
use crate::decode::sweep::profiles::ProfileEntity;
use crate::feature::definitions::FeatureDefinition;
use crate::feature::definitions::FeatureParameterFrame;
use crate::feature::definitions::FeatureParameterFrameKind;
use crate::feature::definitions::FeatureParameterFrameOwner;
use crate::feature::schema::SchemaClass;
use crate::lane_refusal::LaneRefusals;
use crate::test_support::blank_definition;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::NonZeroLength;
use cadmpeg_ir::scalar::PositiveLength;
use std::collections::BTreeMap;

fn finite_local_system(values: [f64; 12]) -> cadmpeg_ir::units::FiniteVector<12> {
    cadmpeg_ir::units::FiniteVector::new(values).expect("finite local system fixture")
}

fn local_system_frame(values: [f64; 12]) -> FeatureParameterFrame {
    FeatureParameterFrame {
        kind: FeatureParameterFrameKind::LocalSystem,
        owner: FeatureParameterFrameOwner::PlacementRecord,
        body: Vec::new(),
        decoded_values: Some(finite_local_system(values)),
        offset: 1,
    }
}

/// A scan whose one definition, owned by the feature of the same schema id, holds these frames.
fn local_system_scan(
    feature_id: u32,
    parameter_frames: Vec<FeatureParameterFrame>,
) -> crate::container::ContainerScan<'static> {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.definitions.push(FeatureDefinition {
        parameter_frames,
        ..blank_definition(feature_id, Some(feature_id))
    });
    scan
}

#[test]
// These checked constructors must accept the explicit test fixtures.
fn interpolation_spline_remains_a_closed_extrusion_profile() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root admitted");
    let sketch_id = SketchId::mint("creo:model:sketch#spline".to_string()).unwrap();
    let spline_id = SketchEntityId::mint("creo:model:sketch_entity#spline".to_string()).unwrap();
    let first_line_id =
        SketchEntityId::mint("creo:model:sketch_entity#first-line".to_string()).unwrap();
    let second_line_id =
        SketchEntityId::mint("creo:model:sketch_entity#second-line".to_string()).unwrap();
    let spline = SectionGeometry::Nurbs {
        curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            3,
            vec![2.0, 2.0, 2.0, 2.0, 5.0, 5.0, 5.0, 5.0],
            vec![
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 0.552_284_749_8),
                Point2::new(0.552_284_749_8, 1.0),
                Point2::new(0.0, 1.0),
            ],
            Some(vec![1.0, 0.75, 0.75, 1.0]),
            false,
        )
        .unwrap(),
    };
    let first_line = SectionGeometry::line(Point2::new(0.0, 1.0), Point2::new(0.0, 0.0)).unwrap();
    let second_line = SectionGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap();
    let carriers = carriers(section(
        &sketch_id,
        vec![
            entity(&spline_id, spline.clone()),
            entity(&first_line_id, first_line.clone()),
            entity(&second_line_id, second_line.clone()),
        ],
        vec![vec![
            forward(&spline_id),
            forward(&first_line_id),
            forward(&second_line_id),
        ]],
    ));

    let profiles = crate::decode::with_service_context(|ctx| {
        resolved_sketch_profiles(ctx, &carriers, &sketch_id, 1)
    })
    .expect("resolve the sketch profiles")
    .expect("spline profile");
    assert_eq!(profiles[0][0].start(), [1.0, 0.0]);
    assert_eq!(profiles[0][0].end(), [0.0, 1.0]);
    let ordered = ordered_extrusion_profiles(&ctx, profiles.clone(), &mut LaneRefusals::new())
        .expect("order the extrusion profiles")
        .expect("closed spline");
    let area = ordered[0].area();
    assert_eq!(
        ordered
            .iter()
            .map(|profile| profile.entities().clone())
            .collect::<Vec<_>>(),
        profiles
    );
    assert!(area > 0.0);
    let [inside, outside] =
        profile_strictly_contains_each(&ctx, &profiles[0], [[0.2, 0.2], [2.0, 2.0]])
            .expect("check that the profile strictly contains the point");
    assert!(inside);
    assert!(!outside);
    let diagonal = ProfileEntity::new(
        &ctx,
        SectionGeometry::Nurbs {
            curve: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point2::new(0.0, 0.0), Point2::new(1.0, 1.0)],
                None,
                false,
            )
            .unwrap(),
        },
        false,
    )
    .expect("construct the profile entity")
    .expect("valid profile entity");
    let crossing_line = ProfileEntity::new(
        &ctx,
        SectionGeometry::line(Point2::new(0.0, 1.0), Point2::new(1.0, 0.0)).unwrap(),
        false,
    )
    .expect("construct the profile entity")
    .expect("valid profile entity");
    assert!(
        profile_segments_intersect(&ctx, &diagonal, &crossing_line, 1.0e-9, [None, None])
            .expect("check profile segments intersect")
    );

    for reversed in [false, true] {
        let start = if reversed { [0.0, 1.0] } else { [1.0, 0.0] };
        let end = if reversed { [1.0, 0.0] } else { [0.0, 1.0] };
        let pcurve = extrusion_cap_pcurve(
            &spline,
            reversed,
            start,
            end,
            &"spline extrusion cap fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
        .unwrap();
        let PcurveGeometry::Nurbs { nurbs } = &pcurve else {
            panic!("spline cap pcurve is not NURBS");
        };
        assert_eq!(
            nurbs.pole_rows().weights(),
            Some(vec![1.0, 0.75, 0.75, 1.0])
        );
        let first = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            2.0,
        )
        .expect("spline start");
        let last = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            5.0,
        )
        .expect("spline end");
        assert!((first.u - start[0]).abs() < 1.0e-12);
        assert!((first.v - start[1]).abs() < 1.0e-12);
        assert!((last.u - end[0]).abs() < 1.0e-12);
        assert!((last.v - end[1]).abs() < 1.0e-12);
        assert_eq!(
            extrusion_side_uvs(
                &spline,
                reversed,
                start,
                end,
                ExtrusionSpan::new(-2.0, 3.0).expect("valid span fixture"),
            ),
            [
                [[2.0, 0.0], [5.0, 0.0]],
                [[5.0, 0.0], [5.0, 1.0]],
                [[2.0, 1.0], [5.0, 1.0]],
                [[2.0, 0.0], [2.0, 1.0]],
            ]
        );
    }

    let transform = crate::placement::FeatureSectionTransform::new(
        1,
        Some(1),
        [10.0, 20.0, 30.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        0,
    )
    .expect("valid section frame");
    let mut refusal = crate::lane_refusal::LaneRefusals::new();
    let mut diagnostics =
        crate::lane_refusal::LaneRefusalContext::new(&"spline side surface fixture", &mut refusal);
    let side = extrusion_brep_side_surface(
        &transform,
        &spline,
        false,
        [[1.0, 0.0], [0.0, 1.0]],
        ExtrusionSpan::new(-2.0, 3.0).expect("valid span fixture"),
        &mut diagnostics,
    )
    .expect("spline side surface");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(side)) = side else {
        panic!("spline side surface is not NURBS");
    };
    assert_eq!((side.u_degree(), side.v_degree()), (3, 1));
    assert_eq!(
        side.u_knots().as_slice(),
        [2.0, 2.0, 2.0, 2.0, 5.0, 5.0, 5.0, 5.0]
    );
    assert_eq!(side.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(
        side.poles().into_iter().next().unwrap(),
        Point3::new(11.0, 20.0, 28.0)
    );
    assert_eq!(
        side.poles().into_iter().nth(1).unwrap(),
        Point3::new(11.0, 20.0, 33.0)
    );
    assert_eq!(
        side.poles().into_iter().nth(6).unwrap(),
        Point3::new(10.0, 21.0, 28.0)
    );
    assert_eq!(
        side.poles().into_iter().nth(7).unwrap(),
        Point3::new(10.0, 21.0, 33.0)
    );
    assert_eq!(
        side.pole_grid().weights().map(|rows| rows.concat()),
        Some([1.0, 1.0, 0.75, 0.75, 0.75, 0.75, 1.0, 1.0].to_vec())
    );
}

#[test]
fn extrusion_profiles_wind_their_holes_against_the_outer_profile() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root admitted");
    let rectangle = |minimum: [f64; 2], maximum: [f64; 2], clockwise: bool| {
        let mut points = [
            minimum,
            [maximum[0], minimum[1]],
            maximum,
            [minimum[0], maximum[1]],
        ];
        if clockwise {
            points.reverse();
        }
        (0..4)
            .map(|index| {
                let start = points[index];
                let end = points[(index + 1) % 4];
                ProfileEntity::new(
                    &ctx,
                    SectionGeometry::line(
                        Point2::new(start[0], start[1]),
                        Point2::new(end[0], end[1]),
                    )
                    .expect("valid test fixture"),
                    false,
                )
                .expect("construct the profile entity")
                .expect("valid profile entity")
            })
            .collect::<ExtrusionProfile>()
    };
    let outer = rectangle([-2.0, -2.0], [2.0, 2.0], false);
    let hole = rectangle([-1.0, -1.0], [1.0, 1.0], true);
    let profiles = ordered_extrusion_profiles(
        &ctx,
        vec![hole.clone(), outer.clone()],
        &mut LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .expect("strict outer and hole");
    let outer_area = profiles[0].area();
    assert_eq!(profiles[0].entities(), &outer);
    assert!(outer_area > 0.0);
    assert!(profiles[1].area() < 0.0);

    let same_winding = rectangle([-1.0, -1.0], [1.0, 1.0], false);
    let turned = ordered_extrusion_profiles(
        &ctx,
        vec![outer.clone(), same_winding.clone()],
        &mut LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .expect("a hole stored with the winding of the outer profile");
    assert_eq!(turned[0].entities(), &outer);
    assert_eq!(turned[1].area().to_bits(), profiles[1].area().to_bits());
    let ends = |entity: &ProfileEntity| [entity.start(), entity.end()];
    assert_eq!(
        turned[1].entities().iter().map(ends).collect::<Vec<_>>(),
        same_winding
            .iter()
            .rev()
            .map(|entity| [entity.end(), entity.start()])
            .collect::<Vec<_>>()
    );
    assert!(ordered_extrusion_profiles(
        &ctx,
        vec![
            rectangle([-2.0, -2.0], [2.0, 2.0], false),
            rectangle([1.0, -1.0], [3.0, 1.0], true),
        ],
        &mut LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .is_none());

    let circular_hole = [
        (std::f64::consts::PI, 0.0, [-0.5, 0.0], [0.5, 0.0]),
        (
            std::f64::consts::TAU,
            std::f64::consts::PI,
            [0.5, 0.0],
            [-0.5, 0.0],
        ),
    ]
    .into_iter()
    .map(|(end_angle, start_angle, _, _)| {
        ProfileEntity::new(
            &ctx,
            SectionGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(0.5).expect("finite length fixture"),
                Angle::new(start_angle).expect("finite angle fixture"),
                Angle::new(end_angle).expect("finite angle fixture"),
            )
            .expect("valid test fixture"),
            true,
        )
        .expect("construct the profile entity")
        .expect("valid profile entity")
    })
    .collect::<ExtrusionProfile>();
    let profiles = ordered_extrusion_profiles(
        &ctx,
        vec![circular_hole, rectangle([-2.0, -2.0], [2.0, 2.0], false)],
        &mut LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .expect("arc-bounded hole");
    assert!(matches!(
        profiles[1].entities()[0].geometry(),
        crate::decode::sweep::profiles::ProfileGeometry::Arc { .. }
    ));
}

#[test]
fn extrusion_profile_intersections_include_analytic_tangency() {
    let full_upper_circle = ([0.0, 0.0], 1.0, 0.0, std::f64::consts::PI);
    assert!(line_arc_intersect(
        [[-2.0, 1.0], [2.0, 1.0]],
        full_upper_circle,
        1.0e-9,
        [None, None]
    ));
    assert!(!line_arc_intersect(
        [[-2.0, 1.1], [2.0, 1.1]],
        full_upper_circle,
        1.0e-9,
        [None, None]
    ));
    assert!(arcs_intersect(
        full_upper_circle,
        ([2.0, 0.0], 1.0, std::f64::consts::PI, std::f64::consts::PI),
        1.0e-9,
        [None, None]
    ));
    assert!(!arcs_intersect(
        full_upper_circle,
        ([3.0, 0.0], 1.0, std::f64::consts::PI, std::f64::consts::PI),
        1.0e-9,
        [None, None]
    ));
}

#[test]
fn equal_opposite_cap_planes_define_symmetric_extent() {
    let extent = extrusion_extent_and_direction(
        [0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0],
        [
            ([0.0, 4.0, 0.0], [0.0, 1.0, 0.0]),
            ([0.0, -4.0, 0.0], [0.0, 1.0, 0.0]),
            ([3.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ],
    );

    assert_eq!(
        extent,
        Some((
            ExtrudeExtent::Symmetric(NonZeroLength::new(8.0).expect("nonzero length fixture")),
            [0.0, -1.0, 0.0]
        ))
    );
}

#[test]
fn thicken_plane_offsets_require_parallel_agreeing_oriented_distances() {
    let plane = |origin, normal| PlaneEquation { origin, normal };
    let mut planes = BTreeMap::from([
        (11, plane([0.0, 2.0, 0.0], [0.0, -1.0, 0.0])),
        (12, plane([4.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
        (201, plane([0.0, -3.0, 0.0], [0.0, 1.0, 0.0])),
        (202, plane([-1.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
    ]);
    let transitions = [(11, 201), (12, 202), (13, 203)];
    let row = |id, reversed| crate::surface::SurfaceRow {
        id,
        kind: crate::surface::SurfaceKind::Plane,
        feature_id: if id >= 200 { 17 } else { 3 },
        reversed,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: usize::try_from(id).expect("fixture index fits usize"),
    };
    let mut rows = vec![
        row(11, true),
        row(12, false),
        row(201, false),
        row(202, true),
    ];

    assert_eq!(
        thicken_plane_offset(&transitions, &planes, &rows),
        Some((
            PositiveLength::new(5.0).expect("thickness"),
            ThickenSide::Reverse
        ))
    );

    planes.get_mut(&201).expect("plane").origin[1] = 7.0;
    planes.get_mut(&202).expect("plane").origin[0] = 9.0;
    assert_eq!(
        thicken_plane_offset(&transitions, &planes, &rows),
        Some((
            PositiveLength::new(5.0).expect("thickness"),
            ThickenSide::Forward
        ))
    );

    planes.get_mut(&202).expect("plane").origin[0] = -2.0;
    assert_eq!(thicken_plane_offset(&transitions, &planes, &rows), None);

    planes.get_mut(&202).expect("plane").origin[0] = -1.0;
    planes.get_mut(&202).expect("plane").normal = [0.0, 1.0, 0.0];
    assert_eq!(thicken_plane_offset(&transitions, &planes, &rows), None);

    planes.get_mut(&202).expect("plane").normal = [1.0, 0.0, 0.0];
    rows[3].reversed = false;
    assert_eq!(thicken_plane_offset(&transitions, &planes, &rows), None);
}

#[test]
fn coordinate_system_feature_rejects_a_reflected_local_system() {
    let scan = local_system_scan(
        7,
        vec![local_system_frame([
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, -1.0, 5.0, 6.0, 7.0,
        ])],
    );

    assert_eq!(
        service_schema_operation(
            &scan,
            &CadIr::empty(),
            7,
            Some(SchemaClass::CoordinateSystem),
            "PRT_CSYS_DEF"
        ),
        Operation::CoordinateSystem(None)
    );
}

#[test]
fn coordinate_system_feature_takes_a_local_system_within_the_document_angle() {
    let operation = |skew: f64| {
        service_schema_operation(
            &local_system_scan(
                7,
                vec![local_system_frame([
                    1.0, 0.0, 0.0, skew, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0,
                ])],
            ),
            &CadIr::empty(),
            7,
            Some(SchemaClass::CoordinateSystem),
            "PRT_CSYS_DEF",
        )
    };
    let frame = CoordinateFrame::new(
        Point3::new(5.0, 6.0, 7.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(1.0e-10, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    );
    assert!(frame.is_some());
    assert_eq!(operation(1.0e-10), Operation::CoordinateSystem(frame));
    assert_eq!(operation(1.0e-9), Operation::CoordinateSystem(None));
}
