// SPDX-License-Identifier: Apache-2.0
use super::{assert_valid, decode};
use crate::loss::CreoLossCode;
use crate::test_support::build_prt;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| std::iter::once(0xed).chain(value.to_be_bytes()))
        .collect()
}

fn row(frame_z: f64, one_point: bool) -> Vec<u8> {
    row_at(5.0, frame_z, one_point)
}

fn row_at(outline_z: f64, frame_z: f64, one_point: bool) -> Vec<u8> {
    let mut bytes = b"\xe0\x00srf_array\0\xf8\x01".to_vec();
    bytes.extend([4, 0x22, 7, 1, 1, 0]);
    let end = if one_point {
        [-2.0, -3.0, outline_z]
    } else {
        [2.0, 3.0, outline_z]
    };
    bytes.extend(scalars(&[-2.0, -3.0, 2.0, 3.0, -2.0, -3.0, outline_z]));
    bytes.extend(scalars(&end));
    bytes.push(0xe3);
    bytes.extend(scalars(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, frame_z,
    ]));
    bytes.extend([0xe1, 0xe3]);
    bytes.extend(b"\xe0\x00crv_array\0\xf3\xf8\0");
    bytes
}

#[test]
fn construction_namespaces_keep_complete_planes_out_of_solid_topology() {
    for (section, namespace) in [
        ("ND:0:ActDatums:0", "actdatums"),
        ("ND:0:NovisGeom:0", "novisgeom"),
    ] {
        let result = decode(build_prt("test", &[(section, row(5.0, false))]));
        assert_valid(&result);
        let id = format!("creo:{namespace}:surface#4");
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id.as_str() == id)
            .expect("stored construction plane");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("stored plane carrier");
        };
        assert_eq!(plane.origin().get().z, 5.0);
        assert!(result.ir().geometry.faces.is_empty());
        assert!(result.ir().geometry.bodies.is_empty());
    }
}

#[test]
fn conflicting_frames_leave_active_datums_unread_and_keep_hidden_outline_assumptions() {
    for section in ["ND:0:ActDatums:0", "ND:0:NovisGeom:0"] {
        let result = decode(build_prt("test", &[(section, row(-5.0, false))]));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
        let inferred = section == "ND:0:NovisGeom:0";
        assert_eq!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
            &surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) if plane.origin().get().z == 5.0
        )), inferred);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == CreoLossCode::ConstructionPlaneEnvelopeAssumed.kind() }),
            inferred
        );
    }
}

#[test]
fn hidden_point_outlines_keep_the_complete_stored_frame() {
    for z in [5.0, 4.0] {
        let result = decode(build_prt("test", &[("ND:0:NovisGeom:0", row(z, true))]));
        let plane = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find_map(|s| match &s.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                _ => None,
            });
        let plane = plane.expect("complete stored hidden frame");
        assert_eq!(plane.origin().get().z, z);
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
    }
    let active = decode(build_prt("test", &[("ND:0:ActDatums:0", row(4.0, true))]));
    assert!(!active.ir().geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
    )));
    assert!(active
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
}

#[test]
fn a_visible_plane_with_the_same_number_keeps_its_own_namespace() {
    let result = decode(build_prt(
        "test",
        &[
            ("ND:0:NovisGeom:0", row(5.0, false)),
            ("ND:0:VisibGeom:0", row_at(8.0, 8.0, false)),
        ],
    ));
    assert!(!result.ir().geometry.surfaces.iter().any(|s| s.id.as_str() == "creo:visibgeom:surface#4" && matches!(s.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(ref plane)) if plane.origin().get().z == 5.0)));
}

fn named_row(z: f64) -> Vec<u8> {
    let mut bytes = b"\xe0\x00srf_array\0\xf8\x01\xf7\x03\xfb\xe3\xe0\x01geom_id\0\x04\xe0\x01geom_type\0\x22\xe0\x01feat_id\0\x07\xe0\x01orient\0\x01\xe0\x01boundary_type\0\x01\xe0\x01next_geom_ptr\0\x00\xe0\x02envlp\0\xf9\x02\x02".to_vec();
    bytes.extend(scalars(&[-2.0, -3.0, 2.0, 3.0]));
    bytes.extend(b"\xe0\x02outline\0\xf9\x02\x03");
    bytes.extend(scalars(&[-2.0, -3.0, 5.0, 2.0, 3.0, 5.0]));
    bytes.extend(b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    bytes.extend(scalars(&[
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, z,
    ]));
    bytes.extend(b"\xe0\x00frst_cntr_ptr\0\xf1\xe1");
    bytes
}

#[test]
fn named_construction_plane_records_require_agreeing_complete_frames() {
    for section in ["ND:0:ActDatums:0", "ND:0:NovisGeom:0"] {
        for (z, placed) in [(5.0, true), (-5.0, false)] {
            let result = decode(build_prt("test", &[(section, named_row(z))]));
            let count = result
                .ir()
                .geometry
                .surfaces
                .iter()
                .filter(|s| {
                    matches!(
                        s.geometry,
                        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
                    )
                })
                .count();
            assert_eq!(count, usize::from(placed));
            assert!(!result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::ConstructionPlaneEnvelopeAssumed.kind()));
            if !placed {
                assert!(result
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
            }
        }
    }
}

#[test]
fn active_datum_history_keeps_the_stored_origin_and_parameter_axis() {
    let mut bytes = b"\xe0\x00srf_array\0\xf8\x01".to_vec();
    bytes.extend([4, 0x22, 7, 1, 1, 0]);
    bytes.extend(scalars(&[
        -2.0, -3.0, 2.0, 3.0, 4.0, 7.0, 5.0, 10.0, 11.0, 5.0,
    ]));
    bytes.push(0xe3);
    bytes.extend(scalars(&[
        0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 7.0, 9.0, 5.0,
    ]));
    bytes.extend([0xe1, 0xe3]);
    let result = decode(build_prt("test", &[("ND:0:ActDatums:0", bytes)]));
    let feature = crate::test_support::test_design::feature(result.ir(), 7);
    let plane = crate::test_support::test_design::datum_plane(feature).expect("stored datum frame");
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(7.0, 9.0, 5.0)
    );
    assert_eq!(
        *plane.x_axis.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
    );
}

fn hidden_stream(count: u8, body: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00srf_array\0\xf8".to_vec();
    bytes.push(count);
    bytes.extend([4, 0x22, 7, 0xf6, 0xf6, 0]);
    bytes.extend(body);
    bytes.extend(b"\xe0\x00crv_array\0\xf3\xf8\0");
    bytes
}

#[test]
fn hidden_boundary_plane_reads_the_compound_frame_close_after_a_class_reference() {
    for close in [0xe3, 0xe2] {
        let mut body = vec![
            0x48, 0x24, 0, 0xe4, 0x2f, 0x24, 0, 0xe4, 0x48, 0x44, 0, 0x48, 0x5f, 0x40, 0x48, 0x41,
            0x80, 0x48, 0x34, 0, 0x48, 0x5f, 0x40, 0x48, 0x2e, 0, 0xf7, 0x0c, 0xe3, 0x10, 0x18,
            0xe6, 0x10, 0x18, 0x10, 0x18, 0x48, 0x3e, 0, 0x48, 0x5f, 0x40, 0x48, 0x39, 0,
        ];
        body.extend([close, 0xf7, 0x14, 8, 0, 0x18, 0xe6, 0xe1, 0xe3]);
        let result = decode(build_prt(
            "test",
            &[("ND:0:NovisGeom:0", hidden_stream(1, &body))],
        ));
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "creo:novisgeom:surface#4")
            .expect("stored or inferred plane");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("plane carrier");
        };
        let stored = close == 0xe3;
        assert_eq!(
            plane.origin().get(),
            if stored {
                cadmpeg_ir::math::Point3::new(-30.0, -125.0, -25.0)
            } else {
                cadmpeg_ir::math::Point3::new(-40.0, -125.0, -35.0)
            }
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == CreoLossCode::ConstructionPlaneEnvelopeAssumed.kind() }),
            !stored
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.code == CreoLossCode::ConstructionPlaneUnread.kind() }),
            !stored
        );
    }
}

#[test]
fn incomplete_hidden_surface_tables_keep_the_outline_and_count_the_unread_frame() {
    for (count, inferred) in [(1, false), (2, true)] {
        let mut body = scalars(&[-2.0, -3.0, 2.0, 3.0, -2.0, -3.0, 5.0, 2.0, 3.0, 5.0]);
        body.extend([0xf7, 0x0c, 0xe3]);
        body.extend([0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe4]);
        body.extend(scalars(&[5.0]));
        body.extend([0xe1, 0xe3]);
        let result = decode(build_prt(
            "test",
            &[("ND:0:NovisGeom:0", hidden_stream(count, &body))],
        ));
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "creo:novisgeom:surface#4")
            .expect("hidden plane retained");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("plane carrier");
        };
        assert_eq!(
            plane.origin().get(),
            if inferred {
                cadmpeg_ir::math::Point3::new(-2.0, -3.0, 5.0)
            } else {
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 5.0)
            }
        );
        for code in [
            CreoLossCode::ConstructionPlaneUnread,
            CreoLossCode::ConstructionPlaneEnvelopeAssumed,
        ] {
            assert_eq!(
                result
                    .report()
                    .losses
                    .iter()
                    .filter(|loss| loss.code == code.kind())
                    .count(),
                usize::from(inferred)
            );
        }
    }
}

#[test]
fn hidden_envelopes_share_constant_low_byte_replacements_with_the_surface_stream() {
    for (selector, framed, assumed) in [
        (0x0c, true, false),
        (0x03, false, true),
        (0x07, false, false),
    ] {
        let mut body = vec![
            0x10, 0x00, selector, 0xf0, 0x0f, 0x93, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xd2,
        ];
        body.extend([0x10, 0x00, selector, 0xf0]);
        body.extend(scalars(&[5.0]));
        body.extend([0x0f, 0x93, 0xcc, 0xcc, 0xcc, 0xcc, 0xcc, 0xd2]);
        body.extend(scalars(&[5.0]));
        body.push(0xe3);
        body.extend([0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe4]);
        body.extend(scalars(&[5.0]));
        body.extend([0xe1, 0xe3]);
        let result = decode(build_prt(
            "test",
            &[("ND:0:NovisGeom:0", hidden_stream(1, &body))],
        ));
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == "creo:novisgeom:surface#4");
        assert_eq!(
            surface.is_some_and(|surface| matches!(
                surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )),
            framed || assumed
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()),
            !framed
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::ConstructionPlaneEnvelopeAssumed.kind()),
            assumed
        );
    }
}

#[test]
fn repeated_point_outline_tokens_do_not_move_a_complete_hidden_frame() {
    for origin in [0.0, -100.0] {
        let mut body = vec![0x18, 0xe6, 0x18, 0xe7, 5, 0xe3];
        body.extend([0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe4]);
        body.extend(scalars(&[origin]));
        body.extend([0xe1, 0xf7, 0x0f, 0xe3]);
        let result = decode(build_prt(
            "test",
            &[("ND:0:NovisGeom:0", hidden_stream(1, &body))],
        ));
        let plane = result.ir().geometry.surfaces.iter().find_map(|surface| {
            if surface.id.as_str() != "creo:novisgeom:surface#4" {
                return None;
            }
            match &surface.geometry {
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) => Some(plane),
                _ => None,
            }
        });
        assert_eq!(
            plane
                .expect("complete stored hidden frame")
                .origin()
                .get()
                .z,
            origin
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::ConstructionPlaneEnvelopeAssumed.kind()));
    }
    let mut bad_frame = vec![0x18, 0xe6, 0x18, 0xe7, 5, 0xe3];
    bad_frame.extend([0x0f, 0x18, 0xe5, 0x10, 0x18, 0xe5, 0x0f, 0x18, 0xe4]);
    bad_frame.extend(scalars(&[-100.0]));
    bad_frame.extend([0xe1, 0xf7, 0x0f, 0xe3]);
    let refused = decode(build_prt(
        "test",
        &[("ND:0:NovisGeom:0", hidden_stream(1, &bad_frame))],
    ));
    assert!(!refused
        .ir()
        .geometry
        .surfaces
        .iter()
        .any(|surface| matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        )));
    assert!(refused
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
}
