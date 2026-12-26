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
fn construction_planes_with_conflicting_frames_remain_unread_with_a_loss() {
    for section in ["ND:0:ActDatums:0", "ND:0:NovisGeom:0"] {
        let result = decode(build_prt("test", &[(section, row(-5.0, false))]));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == CreoLossCode::ConstructionPlaneUnread.kind()));
        assert!(!result.ir().geometry.surfaces.iter().any(|s| matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        )));
    }
}

#[test]
fn hidden_point_outlines_require_a_point_in_the_stored_plane() {
    for (z, placed) in [(5.0, true), (4.0, false)] {
        let result = decode(build_prt("test", &[("ND:0:NovisGeom:0", row(z, true))]));
        assert_eq!(
            result.ir().geometry.surfaces.iter().any(|s| matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )),
            placed
        );
    }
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
