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
        let range = |points| {
            let mut geometry = circle.clone();
            let selected = crate::decode::with_service_context(|ctx| {
                super::super::bounded_cylinder_circle_parameter_range(
                    ctx,
                    &scan,
                    &mut geometry,
                    [10, 0],
                    &surfaces,
                    points,
                    &crate::decode::source_carriers::SourceUnitCarriers::default(),
                )
            })
            .expect("bounded circle interval");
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

fn synthetic_bounded_cylinder_scan(
    face_id: u8,
    angular_bounds: [f64; 2],
    axial_bounds: [f64; 2],
    origin: [f64; 3],
    radius: f64,
) -> crate::container::ContainerScan<'static> {
    let encode_f64 = |out: &mut Vec<u8>, value: f64| {
        if value == 0.0 {
            out.push(0x18);
        } else if value == 1.0 {
            out.push(0xe4);
        } else {
            out.push(if value.to_be_bytes()[0] == 0x3f {
                0x28
            } else {
                0x2d
            });
            out.extend_from_slice(&value.to_be_bytes()[1..]);
        }
    };
    let mut payload = vec![face_id, 0x24, 4, 1, 0, 0];
    encode_f64(&mut payload, angular_bounds[0]);
    encode_f64(&mut payload, angular_bounds[1]);
    encode_f64(&mut payload, axial_bounds[0]);
    encode_f64(&mut payload, axial_bounds[1]);
    let box_min = [
        origin[0] - radius,
        origin[1] - radius,
        origin[2] + axial_bounds[0],
    ];
    let box_max = [
        origin[0] + radius,
        origin[1] + radius,
        origin[2] + axial_bounds[1],
    ];
    for value in box_min.into_iter().chain(box_max) {
        encode_f64(&mut payload, value);
    }
    payload.push(0xe3);
    let mut scan = crate::test_support::empty_container_scan();
    scan.surfaces.parameters =
        crate::decode::with_service_context(|ctx| crate::surface::parameter_records(ctx, &payload))
            .expect("synthetic bounded cylinder envelope");
    scan
}

#[test]
fn bounded_cylinder_projects_out_axial_residual_when_orienting_circle() {
    let origin = [1000.0, 0.0, 0.0];
    let radius = 0.5;
    let scan = synthetic_bounded_cylinder_scan(
        10,
        [0.0, std::f64::consts::FRAC_PI_2],
        [0.0, 4.0],
        origin,
        radius,
    );
    let surfaces = [model_surface(
        10,
        cylinder_geometry(origin, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], radius),
    )];
    let mut geometry = CurveGeometry::Solved(circle_geometry(
        origin,
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        radius,
    ));
    let points = [[1000.5, 0.0, 1.0e-6], [1000.0, 0.5, 0.0]];
    let selected = crate::decode::with_service_context(|ctx| {
        super::super::bounded_cylinder_circle_parameter_range(
            ctx,
            &scan,
            &mut geometry,
            [10, 0],
            &surfaces,
            points,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("bounded circle interval")
    .expect("axial residual must be projected out before CircleCurve::try_new");
    assert!(selected[0].abs() < 1.0e-12);
    assert!((selected[1] - std::f64::consts::FRAC_PI_2).abs() < 1.0e-6);
}

#[test]
fn bounded_cylinder_lifts_angles_across_seam_and_skips_full_turn() {
    let scan = synthetic_bounded_cylinder_scan(10, [2.5, 4.0], [0.0, 4.0], [0.0, 0.0, 0.0], 2.0);
    let surfaces = [model_surface(
        10,
        cylinder_geometry([0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 2.0),
    )];
    let mut geometry = CurveGeometry::Solved(circle_geometry(
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
    ));
    let p0 = [2.0 * 2.5_f64.cos(), 2.0 * 2.5_f64.sin(), 0.0];
    let p1 = [2.0 * 4.0_f64.cos(), 2.0 * 4.0_f64.sin(), 0.0];
    let selected = crate::decode::with_service_context(|ctx| {
        super::super::bounded_cylinder_circle_parameter_range(
            ctx,
            &scan,
            &mut geometry,
            [10, 0],
            &surfaces,
            [p0, p1],
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("bounded circle interval across seam")
    .expect("seam-crossing arc should be lifted into [2.5, 4.0]");
    assert!(selected[0].abs() < 1.0e-12);
    assert!((selected[1] - 1.5).abs() < 1.0e-9);
}
