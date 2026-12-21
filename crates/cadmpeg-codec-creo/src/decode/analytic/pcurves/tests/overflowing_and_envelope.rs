// SPDX-License-Identifier: Apache-2.0

use super::*;

fn overflowing_plane_surface(face_id: u32) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{face_id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(f64::MAX, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    }
}

fn unit_plane_surface(face_id: u32) -> Surface {
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{face_id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid PlaneSurface fixture"),
        )),
        source_object: None,
    }
}

#[test]
fn a_two_chart_path_with_an_overflowing_sample_is_mapped_and_mismatched() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([overflowing_plane_surface(7), unit_plane_surface(8)]);
    let pcurve = crate::curve::TwoChartPcurveSamples {
        curve_id: 9,
        faces: [7, 8],
        samples: vec![
            [[f64::MAX, 0.0], [0.0, 0.0]],
            [[-f64::MAX, 1.0], [0.0, 1.0]],
        ],
        offset: 0,
    };
    assert!(matches!(
        map_two_chart_endpoint_sets(
            &evaluation_ctx,
            &scan,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            &pcurve,
            &crate::decode::source_carriers::SourceUnitCarriers::default()
        )
        .expect("map two chart endpoint sets"),
        TwoChartMapping::Mapped {
            endpoint_sets: Some(TwoChartEndpointSets::Both(_)),
            missing_surface_paths: 0,
            unevaluable_paths: 0,
            surface_mismatch: true,
        }
    ));
}

#[test]
fn model_surface_index_selects_the_surface_a_scan_selects() {
    let surface = |id: &str| Surface {
        id: SurfaceId::mint(id.to_string()).expect("identity grammar"),
        ..unit_plane_surface(1)
    };
    let surfaces = [
        surface("creo:visibgeom:surface#7"),
        surface("creo:visibgeom:surface#7"),
        surface("creo:novisgeom:surface#7"),
        surface("creo:novisgeom:surface#8"),
        surface("creo:actdatums:surface#8"),
        surface("creo:actdatums:surface#9"),
        surface("creo:visibgeom:surface#05"),
        surface("creo:visibgeom:surface#+5"),
        surface("creo:visibgeom:surface#10"),
        surface("creo:visibgeom:surface#010"),
        surface("creo:visibgeom:curve#11"),
        surface("creo:visibgeom:surface#4294967295"),
        surface("creo:visibgeom:surface#4294967296"),
    ];
    let index = ModelSurfaceIndex::new(&surfaces);
    let selected = |face_id| index.unique(face_id).map(std::ptr::from_ref);

    assert_eq!(selected(7), None);
    assert_eq!(selected(8), Some(std::ptr::from_ref(&surfaces[3])));
    assert_eq!(selected(9), Some(std::ptr::from_ref(&surfaces[5])));
    assert_eq!(selected(5), None);
    assert_eq!(selected(10), Some(std::ptr::from_ref(&surfaces[8])));
    assert_eq!(selected(11), None);
    assert_eq!(selected(u32::MAX), Some(std::ptr::from_ref(&surfaces[11])));
    for face_id in (0..=12).chain([u32::MAX]) {
        assert_eq!(
            selected(face_id),
            unique_model_surface(&surfaces, face_id).map(std::ptr::from_ref),
            "face {face_id}"
        );
    }
}

#[test]
fn a_pcurve_path_with_an_overflowing_endpoint_is_mapped() {
    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(overflowing_plane_surface(7));
    let mapped = crate::decode::with_service_context(|ctx| {
        super::super::map_pcurve_paths(
            ctx,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            [(
                std::num::NonZeroU32::new(7),
                [[f64::MAX, 0.0], [-f64::MAX, 5.0]],
            )],
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("map the pcurve paths");
    assert_eq!(mapped.unevaluable_paths, 0);
    assert_eq!(mapped.mapped.len(), 1);
    assert!(mapped.mapped[0].endpoints[0][0].is_nan());
    assert_eq!(mapped.mapped[0].endpoints[1], [0.0, 5.0, 0.0]);
}

#[test]
fn a_pcurve_path_with_an_overflowing_endpoint_withholds_the_curve_carrier() {
    // Face 11's path lifts one endpoint to a point without a finite x. It
    // is a mapped path that no endpoint evidence agrees with, and an
    // evaluable path without a line carrier, so the curve keeps no carrier.
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 0,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [10, 11].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        face_1_endpoints: [[f64::MAX, 2.0], [-f64::MAX, 4.0]],
        offset: 0,
    });
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(10),
        vec![crate::topology::HalfEdgeId {
            curve_id: 7,
            side: crate::topology::Side::Zero,
        }],
    ));
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([unit_plane_surface(10), overflowing_plane_surface(11)]);
    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(diagnostics.mapped_paths, 2);
    assert_eq!(diagnostics.unevaluable_paths, 0);
    assert!(!evidence.contains_key(&7));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");
    assert!(transferred.is_empty(), "{transferred:?}");
    assert!(ir.geometry.curves.is_empty());

    let mut finite = CadIr::empty();
    finite
        .geometry
        .surfaces
        .extend([unit_plane_surface(10), unit_plane_surface(11)]);
    scan.curves.pcurves[0].face_1_endpoints = [[1.0, 2.0], [3.0, 4.0]];
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut finite,
            &mut annotations,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");
    assert_eq!(
        transferred,
        BTreeSet::from([
            CurveId::mint("creo:visibgeom:curve#7".to_string()).expect("identity grammar")
        ])
    );
}

#[test]
fn a_native_pcurve_with_an_overflowing_endpoint_has_no_midpoint_and_no_orientation() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    // The endpoint u = MAX reaches x = +inf on the plane through
    // (MAX, 0, 0). A point outside the finite range aligns with no edge
    // point, so neither pairing aligns.
    let surface = overflowing_plane_surface(7).geometry;
    let endpoints = [[f64::MAX, 0.0], [-f64::MAX, 5.0]];
    assert_eq!(
        super::super::native_pcurve_midpoint(
            &evaluation_ctx,
            &surface,
            endpoints,
            [[9.0, 9.0, 9.0], [0.0, 5.0, 0.0]]
        )
        .expect("compute the native pcurve midpoint"),
        None
    );
    assert_eq!(
        super::super::oriented_native_pcurve_endpoints(
            &evaluation_ctx,
            &surface,
            endpoints,
            [[9.0, 9.0, 9.0], [0.0, 5.0, 0.0]],
        )
        .expect("compute the oriented native pcurve endpoints"),
        None
    );
}

/// A plane through the origin placed by a transform that adds the largest
/// finite x coordinate: the pcurve point u = MAX lifts to a point without
/// a finite x, and u = -MAX lifts onto the plane x = 0.
fn overflowing_placed_plane_surface(face_id: u32) -> Surface {
    let SurfaceGeometry::Solved(plane) = unit_plane_surface(face_id).geometry else {
        panic!("the plane fixture is solved");
    };
    Surface {
        id: SurfaceId::mint(format!("creo:visibgeom:surface#{face_id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(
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
        )),
        source_object: None,
    }
}

#[test]
fn a_two_chart_path_with_an_overflowing_placed_sample_is_a_surface_mismatch() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    // The placed sample reaches x = +inf. It is a mapped sample on both
    // charts, and a point outside the finite range agrees with no point,
    // so the charts do not agree.
    let scan = crate::test_support::empty_container_scan();
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([overflowing_placed_plane_surface(7), unit_plane_surface(8)]);
    let pcurve = crate::curve::TwoChartPcurveSamples {
        curve_id: 9,
        faces: [7, 8],
        samples: vec![
            [[f64::MAX, 0.0], [0.0, 0.0]],
            [[-f64::MAX, 1.0], [0.0, 1.0]],
        ],
        offset: 0,
    };
    assert!(matches!(
        map_two_chart_endpoint_sets(
            &evaluation_ctx,
            &scan,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            &pcurve,
            &crate::decode::source_carriers::SourceUnitCarriers::default()
        )
        .expect("map two chart endpoint sets"),
        TwoChartMapping::Mapped {
            endpoint_sets: Some(TwoChartEndpointSets::Both(_)),
            missing_surface_paths: 0,
            unevaluable_paths: 0,
            surface_mismatch: true,
        }
    ));
}

#[test]
fn a_pcurve_path_with_an_overflowing_placed_endpoint_is_mapped() {
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .push(overflowing_placed_plane_surface(7));
    let mapped = crate::decode::with_service_context(|ctx| {
        super::super::map_pcurve_paths(
            ctx,
            &ModelSurfaceIndex::new(&ir.geometry.surfaces),
            [(
                std::num::NonZeroU32::new(7),
                [[f64::MAX, 0.0], [-f64::MAX, 5.0]],
            )],
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("map the pcurve paths");
    assert_eq!(mapped.unevaluable_paths, 0);
    assert_eq!(mapped.mapped.len(), 1);
    assert_eq!(mapped.mapped[0].endpoints[0], [f64::INFINITY, 0.0, 0.0]);
    assert_eq!(mapped.mapped[0].endpoints[1], [0.0, 5.0, 0.0]);
}

#[test]
fn a_pcurve_path_with_an_overflowing_placed_endpoint_withholds_the_curve_carrier() {
    // Face 11's path lifts one endpoint to a point without a finite x. It
    // is a mapped path that no endpoint evidence agrees with, and an
    // evaluable path without a line carrier, so the curve keeps no carrier.
    let mut scan = crate::test_support::empty_container_scan();
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            id: 7,
            type_byte: 0,
            feature_id: 0,
            directions: [0x01, 0xf6],
            faces: [std::num::NonZeroU32::new(10), std::num::NonZeroU32::new(11)],
            next_edges: [7, 7],
            offset: 0,
        });
    scan.curves.pcurves.push(crate::curve::PcurveEndpoints {
        curve_id: 7,
        faces: [10, 11].map(std::num::NonZeroU32::new),
        face_0_endpoints: [[1.0, 2.0], [3.0, 4.0]],
        face_1_endpoints: [[f64::MAX, 2.0], [-f64::MAX, 4.0]],
        offset: 0,
    });
    scan.topology.loops.push(crate::test_support::closed_loop(
        std::num::NonZeroU32::new(10),
        vec![crate::topology::HalfEdgeId {
            curve_id: 7,
            side: crate::topology::Side::Zero,
        }],
    ));
    let mut ir = CadIr::empty();
    ir.geometry
        .surfaces
        .extend([unit_plane_surface(10), overflowing_placed_plane_surface(11)]);
    let (evidence, diagnostics) = crate::decode::with_service_context(|ctx| {
        pcurve_edge_endpoint_evidence_with_diagnostics(
            ctx,
            &scan,
            &ir,
            &crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("resolve the pcurve edge endpoint evidence");
    assert_eq!(diagnostics.mapped_paths, 2);
    assert_eq!(diagnostics.unevaluable_paths, 0);
    assert!(!evidence.contains_key(&7));
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let transferred = crate::decode::with_service_context(|ctx| {
        transfer_analytic_pcurve_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut Vec::new(),
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("valid source object identity");
    assert!(transferred.is_empty(), "{transferred:?}");
    assert!(ir.geometry.curves.is_empty());
}

#[test]
fn a_native_pcurve_with_an_overflowing_placed_endpoint_has_no_midpoint_and_no_orientation() {
    let evaluation_arena = cadmpeg_core::decode::DecodeArena::new();
    let evaluation_policy = cadmpeg_core::decode::DecodePolicy::service();
    let (evaluation_ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &evaluation_arena,
        &evaluation_policy,
    )
    .expect("evaluation root");

    // The placed endpoint reaches x = +inf. A point outside the finite
    // range aligns with no edge point, so neither pairing aligns: no
    // midpoint is read, and no orientation is found.
    let surface = overflowing_placed_plane_surface(7).geometry;
    let endpoints = [[f64::MAX, 0.0], [-f64::MAX, 5.0]];
    assert_eq!(
        super::super::native_pcurve_midpoint(
            &evaluation_ctx,
            &surface,
            endpoints,
            [[9.0, 9.0, 9.0], [0.0, 5.0, 0.0]]
        )
        .expect("compute the native pcurve midpoint"),
        None
    );
    assert_eq!(
        super::super::oriented_native_pcurve_endpoints(
            &evaluation_ctx,
            &surface,
            endpoints,
            [[9.0, 9.0, 9.0], [0.0, 5.0, 0.0]],
        )
        .expect("compute the oriented native pcurve endpoints"),
        None
    );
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
        let surfaces = [Surface {
            id: SurfaceId::mint("creo:visibgeom:surface#10").expect("surface identity"),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                )
                .expect("cylinder frame"),
            )),
            source_object: None,
        }];
        let circle = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .expect("opposite circle axis"),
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
                Some(CurveId::mint("creo:visibgeom:curve#7").expect("curve identity")),
                Some(selected),
            )
            .expect("ordered interval with a curve");
            let plane = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("end plane"),
            ));
            let projected = super::super::planar_curve_pcurve(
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
