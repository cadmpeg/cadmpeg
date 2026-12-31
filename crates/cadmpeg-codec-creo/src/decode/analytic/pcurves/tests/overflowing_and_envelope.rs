// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::circle_geometry;
use crate::test_support::cylinder_geometry;
use crate::test_support::model_surface;
use crate::test_support::plane_geometry;
use crate::test_support::xy_plane_surface;
use cadmpeg_test_support::ids::mint;

fn overflowing_plane_surface(face_id: u32) -> Surface {
    model_surface(
        face_id,
        plane_geometry([f64::MAX, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]),
    )
}

fn map_overflowing_two_chart(face_7: Surface) -> TwoChartMapping {
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([face_7, xy_plane_surface(8)]);
    let pcurve = crate::curve::TwoChartPcurveSamples {
        curve_id: 9,
        faces: [7, 8],
        samples: vec![
            [[f64::MAX, 0.0], [0.0, 0.0]],
            [[-f64::MAX, 1.0], [0.0, 1.0]],
        ],
        offset: 0,
    };
    crate::decode::with_service_context(|ctx| {
        map_two_chart_endpoint_sets(
            ctx,
            &scan,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            &std::collections::BTreeSet::new(),
            &pcurve,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("map two chart endpoint sets")
}

#[track_caller]
fn assert_face_11_path_withholds_curve_7(
    face_11: Surface,
) -> (
    crate::container::ContainerScan<'static>,
    cadmpeg_ir::AnnotationBuilder,
) {
    let mut scan = curve_7_scan(
        [[1.0, 2.0], [3.0, 4.0]],
        [[f64::MAX, 2.0], [-f64::MAX, 4.0]],
    );
    push_face_10_loop(&mut scan);
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.extend([xy_plane_surface(10), face_11]);
    let (evidence, diagnostics) = diagnose_endpoints(&scan, &ir);
    assert_eq!(diagnostics.mapped_paths, 2);
    assert_eq!(diagnostics.unevaluable_paths, 0);
    assert!(!evidence.contains_key(&7));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let transferred = transfer_carriers(&scan, &mut ir, &mut annotations);
    assert!(transferred.is_empty(), "{transferred:?}");
    assert!(ir.geometry.curves.is_empty());
    (scan, annotations)
}

#[track_caller]
fn assert_no_midpoint_and_no_orientation(surface: &SurfaceGeometry) {
    let endpoints = [[f64::MAX, 0.0], [-f64::MAX, 5.0]];
    let edge = [[9.0, 9.0, 9.0], [0.0, 5.0, 0.0]];
    crate::decode::with_service_context(|ctx| {
        assert_eq!(
            super::super::native_pcurve_midpoint(ctx, surface, endpoints, edge)
                .expect("compute the native pcurve midpoint"),
            None
        );
        assert_eq!(
            super::super::oriented_native_pcurve_endpoints(ctx, surface, endpoints, edge)
                .expect("compute the oriented native pcurve endpoints"),
            None
        );
    });
}

#[test]
fn a_pcurve_path_with_an_overflowing_endpoint_withholds_the_curve_carrier() {
    let (mut scan, mut annotations) =
        assert_face_11_path_withholds_curve_7(overflowing_plane_surface(11));

    let mut finite = CadIr::empty();
    finite
        .geometry
        .surfaces
        .extend([xy_plane_surface(10), xy_plane_surface(11)]);
    scan.curves.pcurves[0].face_1_endpoints = [[1.0, 2.0], [3.0, 4.0]];
    let transferred = transfer_carriers(&scan, &mut finite, &mut annotations);
    assert_eq!(
        transferred,
        BTreeSet::from([
            CurveId::mint("creo:visibgeom:curve#7".to_string()).expect("identity grammar")
        ])
    );
}

fn overflowing_placed_plane_surface(face_id: u32) -> Surface {
    let SurfaceGeometry::Solved(plane) = xy_plane_surface(face_id).geometry else {
        panic!("the plane fixture is solved");
    };
    model_surface(
        face_id,
        SolvedSurfaceGeometry::Transformed(
            cadmpeg_ir::geometry::PlacedSurface::try_new(
                Box::new(plane),
                cadmpeg_ir::transform::Transform::affine([
                    [1.0, 0.0, 0.0, f64::MAX],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                ])
                .expect("affine transform"),
            )
            .expect("valid PlacedSurface fixture"),
        ),
    )
}

#[test]
fn a_two_chart_path_with_an_overflowing_placed_sample_is_a_surface_mismatch() {
    assert!(matches!(
        map_overflowing_two_chart(overflowing_placed_plane_surface(7)),
        TwoChartMapping::Mapped {
            endpoint_sets: Some(TwoChartEndpointSets::Both(_)),
            missing_surface_paths: 0,
            unevaluable_paths: 0,
            surface_mismatch: true,
        }
    ));
}

#[test]
fn a_native_pcurve_with_an_overflowing_placed_endpoint_has_no_midpoint_and_no_orientation() {
    assert_no_midpoint_and_no_orientation(&overflowing_placed_plane_surface(7).geometry);
}
#[test]
fn bounded_cylinder_envelope_selects_the_circle_interval() {
    for axial_upper in [4.0_f64, std::f64::consts::FRAC_PI_2] {
        let mut payload = vec![10, 0x24, 4, 1, 0, 0, 0x18, 0xe4, 0x12];
        if axial_upper == std::f64::consts::FRAC_PI_2 {
            payload.push(0xe4);
        } else {
            payload.push(0x2d);
            payload.extend_from_slice(&axial_upper.to_be_bytes()[1..]);
        }
        for value in [0.0_f64, 0.0, 0.0, 2.0, 2.0, axial_upper] {
            if value == 0.0 {
                payload.push(0x18);
            } else {
                payload.push(if value.to_be_bytes()[0] == 0x3f {
                    0x28
                } else {
                    0x2d
                });
                payload.extend_from_slice(&value.to_be_bytes()[1..]);
            }
        }
        payload.push(0xe3);
        let mut scan = crate::test_support::empty_container_scan();
        scan.surfaces.parameters = crate::decode::with_service_context(|ctx| {
            crate::surface::parameter_records(ctx, &payload)
        })
        .expect("synthetic envelope");
        assert_eq!(scan.surfaces.parameters.len(), 1);
        let surfaces = [model_surface(
            10,
            cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0),
        )];
        let circle = CurveGeometry::Solved(circle_geometry(
            [0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [1.0, 0.0, 0.0],
            2.0,
        ));
        let parameters = crate::uniqueness::UniqueById::new(&scan.surfaces.parameters, |record| {
            record.surface_id
        });
        let range = |points| {
            let mut geometry = circle.clone();
            let selected = super::super::bounded_cylinder_circle_parameter_range(
                &parameters,
                &mut geometry,
                [10, 0],
                (
                    &surfaces,
                    &super::super::ModelSurfacePositions::new(&surfaces),
                ),
                points,
                &crate::decode::source_carriers::SourceUnitCarriers::default(),
            );
            (selected, geometry)
        };
        for points in [
            [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]],
            [[0.0, 2.0, 0.0], [2.0, 0.0, 0.0]],
        ] {
            let (selected, geometry) = range(points);
            let selected = selected.expect("quarter-turn witness");
            assert!(selected[0].abs() < 1.0e-12);
            assert!((selected[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
            cadmpeg_ir::topology::EdgeCarrier::new(
                Some(mint::<CurveId>("creo:visibgeom:curve#7")),
                Some(selected),
            )
            .expect("ordered interval with a curve");
            let plane = SurfaceGeometry::Solved(plane_geometry(
                [0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
            ));
            let projected = crate::decode::analytic::pcurve_geometry::planar_curve_pcurve(
                &plane,
                &geometry,
                &"bounded circle",
                &mut crate::lane_refusal::LaneRefusals::new(),
            )
            .expect("complete circular pcurve");
            assert!(matches!(
                projected,
                cadmpeg_ir::geometry::pcurve::PcurveGeometry::Circle(_)
            ));
            for (parameter, expected) in selected.into_iter().zip(points) {
                let point = cadmpeg_ir::eval::decode::curve_point(
                    cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
                    &geometry,
                    parameter,
                )
                .expect("circle endpoint");
                assert!([point.x, point.y, point.z]
                    .into_iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 1.0e-12));
            }
        }
        assert!(range([[2.0, 0.0, 0.0], [0.0, -2.0, 0.0]]).0.is_none());
    }
}

#[test]
fn bounded_cylinder_projects_out_axial_residual_when_orienting_circle() {
    let origin = [1000.0, 0.0, 0.0];
    let radius = 0.5;
    let frame = crate::surface::PositionalCylinderFrame::new(
        origin,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
        None,
    )
    .expect("cylinder frame");
    let mut geometry = CurveGeometry::Solved(circle_geometry(
        origin,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
    ));
    // z = 1e-8 passes curve_contains_points (<= 1e-7), while |dot(normalize(p0 - c), axis)| = 2e-8 > 1e-9.
    let points = [[1000.5, 0.0, 1.0e-8], [1000.0, 0.5, 0.0]];
    let selected = crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
        &mut geometry,
        points,
        [(frame, [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 4.0]])],
        crate::decode::analytic::edges::CylinderIntervalTolerances {
            position_scale: 1.0e-9,
            angle_eps: 1.0e-9,
        },
    )
    .expect("axial residual must be projected out before CircleCurve::try_new");
    assert!(selected[0].abs() < 1.0e-12);
    assert!((selected[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-6);
}

#[test]
fn bounded_cylinder_lifts_angles_across_seam_and_skips_full_turn() {
    let frame = crate::surface::PositionalCylinderFrame::new(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
        None,
    )
    .expect("cylinder frame");
    let mut geometry = CurveGeometry::Solved(circle_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let p0 = [2.0 * 2.5_f64.cos(), 2.0 * 2.5_f64.sin(), 0.0];
    let p1 = [2.0 * 4.0_f64.cos(), 2.0 * 4.0_f64.sin(), 0.0];
    let tolerances = crate::decode::analytic::edges::CylinderIntervalTolerances {
        position_scale: 1.0e-9,
        angle_eps: 1.0e-9,
    };
    assert!(
        crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
            &mut geometry,
            [p0, p1],
            [(
                frame,
                [[-std::f64::consts::PI, std::f64::consts::PI], [0.0, 4.0]]
            )],
            tolerances,
        )
        .is_none(),
        "full-turn frame alone must be skipped"
    );
    let selected = crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
        &mut geometry,
        [p0, p1],
        [
            (
                frame,
                [[-std::f64::consts::PI, std::f64::consts::PI], [0.0, 4.0]],
            ),
            (frame, [[2.5, 4.0], [0.0, 4.0]]),
        ],
        tolerances,
    )
    .expect("seam-crossing arc should be lifted into [2.5, 4.0]");
    assert!(selected[0].abs() < 1.0e-12);
    assert!((selected[1] - 1.5).abs() < 1.0e-9);
}

#[test]
fn small_radius_circle_interval_uses_position_relative_tolerance() {
    let origin = [-30.0, -2.0, -7.0];
    let radius = 0.2;
    let frame = crate::surface::PositionalCylinderFrame::new(
        origin,
        [0.0, -1.0, 0.0],
        [-1.0, 0.0, 0.0],
        radius,
        None,
    )
    .expect("cylinder frame");
    let tolerances = crate::decode::analytic::edges::CylinderIntervalTolerances {
        position_scale: 1.0e-9,
        angle_eps: 1.0e-10,
    };
    let points = [
        [origin[0] - radius, origin[1] - 0.4, origin[2]],
        [origin[0], origin[1] - 0.4, origin[2] - radius],
    ];
    // Shift circle center by 1.6e-8 (within 1e-9 * 30 = 3e-8, though 2*dr/r = 1.6e-7 > 1e-7).
    let mut within = CurveGeometry::Solved(circle_geometry(
        [origin[0], origin[1] - 0.4, origin[2] + 1.6e-8],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, -1.0],
        radius,
    ));
    let selected = crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
        &mut within,
        points,
        [(frame, [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0]])],
        tolerances,
    )
    .expect("small-radius arc within position-scaled tolerance should be admitted");
    assert!((selected[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-6);

    // Shift beyond position-scaled tolerance (1e-6 >> 3e-8): must stay refused.
    let mut beyond = CurveGeometry::Solved(circle_geometry(
        [origin[0], origin[1] - 0.4, origin[2] + 1.0e-6],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, -1.0],
        radius,
    ));
    assert!(
        crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
            &mut beyond,
            points,
            [(frame, [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0]])],
            tolerances,
        )
        .is_none(),
        "arc offset beyond position-scaled tolerance must be refused"
    );

    // Large circle at origin: 5e-7 exceeds 1e-9 * 100 = 1e-7 even though |x^2+y^2-1| = 1e-8.
    let large_radius = 100.0;
    let large_frame = crate::surface::PositionalCylinderFrame::new(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        large_radius,
        None,
    )
    .expect("large cylinder frame");
    let mut large_off = CurveGeometry::Solved(circle_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        large_radius,
    ));
    assert!(
        crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
            &mut large_off,
            [[large_radius + 5.0e-7, 0.0, 0.0], [0.0, large_radius, 0.0]],
            [(
                large_frame,
                [[0.0, std::f64::consts::FRAC_PI_2], [0.0, 1.0]]
            )],
            tolerances,
        )
        .is_none(),
        "large circle point beyond position-scaled tolerance must be refused"
    );
}

#[test]
fn cylinder_frame_rejects_normal_tilted_by_sqrt_angle_eps() {
    let angle = (1.0e-9_f64).sqrt(); // 3.16e-5 rad: |1 - cos(angle)| ~ 5e-10 <= 1e-9, sin(angle) ~ 3.16e-5 >> 1e-9
    let tilted = [angle.sin(), 0.0, angle.cos()];
    let frame = crate::surface::PositionalCylinderFrame::new(
        [0.0, 0.0, 0.0],
        tilted,
        [angle.cos(), 0.0, -angle.sin()],
        2.0,
        None,
    )
    .expect("tilted cylinder frame");
    let mut geometry = CurveGeometry::Solved(circle_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let points = [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
    let tolerances = crate::decode::analytic::edges::CylinderIntervalTolerances {
        position_scale: 1.0e-3,
        angle_eps: 1.0e-9,
    };
    assert!(
        crate::decode::analytic::edges::circle_interval_in_cylinder_frames(
            &mut geometry,
            points,
            [(frame, [[0.0, std::f64::consts::FRAC_PI_2], [-1.0, 4.0]])],
            tolerances,
        )
        .is_none(),
        "frame axis tilted by sqrt(angle_eps) radians must be refused"
    );
}
