// SPDX-License-Identifier: Apache-2.0

use crate::decode::holes::placement::ExtrusionSpan;
use crate::decode::section::test_support::carriers;
use crate::decode::section::test_support::entity;
use crate::decode::section::test_support::forward;
use crate::decode::section::test_support::section;
use crate::decode::section::SectionGeometry;
use crate::decode::sweep::nurbs::extruded_nurbs_surface;
use crate::decode::sweep::nurbs::tabulated_extruded_nurbs_surface;
use crate::decode::sweep::profiles::circular_pcurve;
use crate::decode::sweep::profiles::extrusion_cap_pcurve;
use crate::decode::sweep::profiles::extrusion_profile_signed_area;
use crate::decode::sweep::profiles::extrusion_side_uvs;
use crate::decode::sweep::profiles::ordered_extrusion_profiles;
use crate::decode::sweep::profiles::oriented_arc_range;
use crate::decode::sweep::profiles::oriented_full_turn_angles;
use crate::decode::sweep::profiles::point_on_profile_arc;
use crate::decode::sweep::profiles::profile_arc;
use crate::decode::sweep::profiles::resolved_sketch_profiles;
use crate::decode::sweep::profiles::ProfileEntity;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::Length;

#[test]
fn spline_extrusion_preserves_directrix_basis_and_weights() {
    let directrix = NurbsCurve::from_lanes(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(4.0, 5.0, 6.0),
            Point3::new(7.0, 8.0, 9.0),
        ],
        Some(vec![1.0, 0.5, 1.0]),
        false,
    )
    .expect("valid directrix");
    let surface = extruded_nurbs_surface(
        &directrix,
        [0.0, 0.0, 4.0],
        &"extrusion directrix fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("valid extrusion surface");

    assert_eq!((surface.u_degree(), surface.v_degree()), (2, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (3, 2));
    assert_eq!(surface.u_knots(), directrix.knots());
    assert_eq!(surface.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(
        surface.poles(),
        [
            Point3::new(1.0, 2.0, 3.0),
            Point3::new(1.0, 2.0, 7.0),
            Point3::new(4.0, 5.0, 6.0),
            Point3::new(4.0, 5.0, 10.0),
            Point3::new(7.0, 8.0, 9.0),
            Point3::new(7.0, 8.0, 13.0),
        ]
    );
    assert_eq!(
        surface.pole_grid().weights().map(|rows| rows.concat()),
        Some([1.0, 1.0, 0.5, 0.5, 1.0, 1.0].to_vec())
    );
}

#[test]
fn tabulated_cylinder_extrusion_uses_length_bearing_v_knots() {
    let directrix = NurbsCurve::from_lanes(
        3,
        vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        vec![
            Point3::new(0.0, 0.0, 8.0),
            Point3::new(1.0, 0.0, 8.0),
            Point3::new(2.0, 0.0, 8.0),
            Point3::new(3.0, 0.0, 8.0),
        ],
        None,
        false,
    )
    .expect("valid directrix");
    let surface = tabulated_extruded_nurbs_surface(
        &directrix,
        [0.0, 0.0, 0.1],
        &"tabulated cylinder length fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("valid tabulated cylinder surface");
    assert_eq!(surface.v_knots().as_slice(), [0.0, 0.0, 0.1, 0.1]);
    assert_eq!(
        surface
            .poles()
            .first()
            .copied()
            .map(cadmpeg_ir::scalar::FinitePoint3::get),
        Some(Point3::new(0.0, 0.0, 8.0))
    );
    assert_eq!(
        surface
            .poles()
            .get(1)
            .copied()
            .map(cadmpeg_ir::scalar::FinitePoint3::get),
        Some(Point3::new(0.0, 0.0, 8.1))
    );
    assert!(tabulated_extruded_nurbs_surface(
        &directrix,
        [0.0, 0.0, 0.0],
        &"zero sweep fixture",
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .is_none());
}

#[test]
fn an_arc_that_starts_a_rounding_step_below_the_seam_starts_at_zero() {
    for start in [-1.0e-15, 0.0, 1.0e-15] {
        let [first, last] = oriented_arc_range(false, start, 1.0).expect("range");
        assert!(first.abs() <= 1.0e-12 && (last - 1.0).abs() <= 1.0e-12);
        let [first, last] = oriented_arc_range(true, -1.0, -start).expect("range");
        assert!(first.abs() <= 1.0e-12 && (last - 1.0).abs() <= 1.0e-12);
    }
}

#[test]
fn extrusion_arc_pcurve_is_exact_in_both_directions() {
    for (start, end, expected_middle) in [
        (0.0, std::f64::consts::PI, Point2::new(2.0, 5.0)),
        (std::f64::consts::PI, 0.0, Point2::new(2.0, 5.0)),
    ] {
        let pcurve = circular_pcurve(
            [2.0, 2.0],
            3.0,
            start,
            end,
            &"circular pcurve fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
        .expect("circular pcurve fixture");
        let first = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            0.0,
        )
        .expect("first endpoint");
        let middle = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            0.5,
        )
        .expect("arc midpoint");
        let last = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            1.0,
        )
        .expect("last endpoint");
        assert!((first.u - (2.0 + 3.0 * start.cos())).abs() < 1.0e-12);
        assert!((first.v - (2.0 + 3.0 * start.sin())).abs() < 1.0e-12);
        assert!((middle.u - expected_middle.u).abs() < 1.0e-12);
        assert!((middle.v - expected_middle.v).abs() < 1.0e-12);
        assert!((last.u - (2.0 + 3.0 * end.cos())).abs() < 1.0e-12);
        assert!((last.v - (2.0 + 3.0 * end.sin())).abs() < 1.0e-12);
    }
}

#[test]
fn extrusion_profile_area_includes_oriented_arc_sector() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root admitted");
    let arc = SectionGeometry::arc(
        Point2::new(0.0, 0.0),
        Length::new(1.0).expect("finite length fixture"),
        Angle::new(0.0).expect("finite angle fixture"),
        Angle::new(std::f64::consts::PI).expect("finite angle fixture"),
    )
    .expect("valid test fixture");
    let line = SectionGeometry::line(Point2::new(-1.0, 0.0), Point2::new(1.0, 0.0))
        .expect("valid test fixture");
    let counterclockwise = vec![
        ProfileEntity::new(&ctx, arc.clone(), false)
            .expect("construct the profile entity")
            .expect("valid profile entity"),
        ProfileEntity::new(&ctx, line.clone(), false)
            .expect("construct the profile entity")
            .expect("valid profile entity"),
    ];
    let clockwise = vec![
        ProfileEntity::new(&ctx, arc, true)
            .expect("construct the profile entity")
            .expect("valid profile entity"),
        ProfileEntity::new(&ctx, line, true)
            .expect("construct the profile entity")
            .expect("valid profile entity"),
    ];
    assert!(
        (extrusion_profile_signed_area(&counterclockwise)
            .expect("positive area")
            .get()
            - std::f64::consts::FRAC_PI_2)
            .abs()
            < 1.0e-12
    );
    assert!(
        (extrusion_profile_signed_area(&clockwise)
            .expect("negative area")
            .get()
            + std::f64::consts::FRAC_PI_2)
            .abs()
            < 1.0e-12
    );
}

#[test]
fn full_turn_arc_remains_a_closed_extrusion_profile() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root admitted");
    let profile = vec![ProfileEntity::new(
        &ctx,
        SectionGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(2.0).expect("finite length fixture"),
            Angle::new(0.0).expect("finite angle fixture"),
            Angle::new(std::f64::consts::TAU).expect("finite angle fixture"),
        )
        .expect("valid test fixture"),
        false,
    )
    .expect("construct the profile entity")
    .expect("valid profile entity")];
    let profiles = ordered_extrusion_profiles(
        &ctx,
        vec![profile.clone()],
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .expect("a full-turn arc is a closed profile");
    let area = profiles[0].area();
    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile.entities().clone())
            .collect::<Vec<_>>(),
        vec![profile]
    );
    assert!((area - 4.0 * std::f64::consts::PI).abs() < 1.0e-12);
    assert_eq!(
        oriented_arc_range(false, 0.0, std::f64::consts::TAU),
        Some([0.0, std::f64::consts::TAU])
    );
    assert_eq!(
        oriented_arc_range(true, 0.0, std::f64::consts::TAU),
        Some([0.0, std::f64::consts::TAU])
    );
}

#[test]
fn circle_remains_a_closed_extrusion_profile() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root admitted");
    let sketch_id =
        SketchId::mint("creo:model:sketch#circle".to_string()).expect("valid test fixture");
    let entity_id = SketchEntityId::mint("creo:model:sketch_entity#circle".to_string())
        .expect("valid test fixture");
    let circle = SectionGeometry::circle(
        Point2::new(1.0, -2.0),
        Length::new(3.0).expect("finite length fixture"),
    )
    .expect("valid test fixture");
    let seam = [4.0, -2.0];
    let carriers = carriers(section(
        &sketch_id,
        vec![entity(&entity_id, circle.clone())],
        vec![vec![forward(&entity_id)]],
    ));

    let profiles = crate::decode::with_service_context(|ctx| {
        resolved_sketch_profiles(ctx, &carriers, &sketch_id, 1)
    })
    .expect("resolve the sketch profiles")
    .expect("one circle profile");
    assert_eq!(
        profiles,
        vec![vec![ProfileEntity::new(&ctx, circle.clone(), false)
            .expect("construct the profile entity")
            .expect("valid profile entity")]]
    );
    let ordered = ordered_extrusion_profiles(
        &ctx,
        profiles.clone(),
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("order the extrusion profiles")
    .expect("closed circle");
    let area = ordered[0].area();
    assert_eq!(
        ordered
            .iter()
            .map(|profile| profile.entities().clone())
            .collect::<Vec<_>>(),
        profiles
    );
    assert!((area - 9.0 * std::f64::consts::PI).abs() < 1.0e-12);

    for reversed in [false, true] {
        let pcurve = extrusion_cap_pcurve(
            &circle,
            reversed,
            seam,
            seam,
            &"extrusion cap fixture",
            &mut crate::lane_refusal::LaneRefusals::new(),
        )
        .expect("extrusion cap pcurve fixture");
        let first = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            0.0,
        )
        .expect("circle seam");
        let middle = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            0.5,
        )
        .expect("circle midpoint");
        let last = cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &pcurve,
            1.0,
        )
        .expect("circle seam");
        assert!((first.u - seam[0]).abs() < 1.0e-12);
        assert!((first.v - seam[1]).abs() < 1.0e-12);
        assert!((middle.u - (1.0 - 3.0)).abs() < 1.0e-12);
        assert!((middle.v + 2.0).abs() < 1.0e-12);
        assert!((last.u - seam[0]).abs() < 1.0e-12);
        assert!((last.v - seam[1]).abs() < 1.0e-12);
        assert_eq!(
            extrusion_side_uvs(
                &circle,
                reversed,
                seam,
                seam,
                ExtrusionSpan::new(-1.0, 2.0).expect("valid span fixture"),
            )[0],
            [
                [oriented_full_turn_angles(reversed)[0], -1.0],
                [oriented_full_turn_angles(reversed)[1], -1.0],
            ]
        );
        assert_eq!(
            profile_arc(
                &ProfileEntity::new(&ctx, circle.clone(), reversed)
                    .expect("construct the profile entity")
                    .expect("valid profile entity")
            ),
            Some((
                [1.0, -2.0],
                3.0,
                0.0,
                if reversed {
                    -std::f64::consts::TAU
                } else {
                    std::f64::consts::TAU
                },
            ))
        );
    }
    assert!(point_on_profile_arc(
        seam,
        profile_arc(
            &ProfileEntity::new(&ctx, circle, false)
                .expect("construct the profile entity")
                .expect("valid profile entity")
        )
        .expect("circle arc"),
        1.0e-9,
    ));
    assert_eq!(
        oriented_full_turn_angles(false),
        [0.0, std::f64::consts::TAU]
    );
    assert_eq!(
        oriented_full_turn_angles(true),
        [std::f64::consts::TAU, 0.0]
    );
}
