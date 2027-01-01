// SPDX-License-Identifier: Apache-2.0

use crate::loss::CreoLossCode;
use crate::test_support::revolved_rows::{body, cone_envelope, scalars, torus_envelope, FRAME};
use crate::test_support::{build_prt, decode_prt, scan_visibgeom, visible_surface};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

#[test]
fn positional_revolved_rows_transfer_and_charge_only_the_short_extent_assumption() {
    for (kind, envelope, suffix) in [
        (0x25, cone_envelope(false), vec![0.5]),
        (0x26, torus_envelope(2.0), vec![2.0, 0.5]),
        (0x26, torus_envelope(0.0), vec![0.0, 0.5]),
    ] {
        for shorten in [false, true] {
            let mut envelope = envelope;
            if shorten {
                *envelope.get_mut(4).expect("low x") += 0.1;
            }
            let mut payload = b"srf_array\0\xf8\x01".to_vec();
            payload.extend_from_slice(&[7, kind, 4, 1, 0, 0]);
            payload.extend(body(envelope, FRAME, &suffix));
            payload.extend_from_slice(b"crv_array\0\xf8\0");
            let result = decode_prt(&build_prt("c", &[("VisibGeom", payload)]));
            let surface = visible_surface(&result.ir().geometry.surfaces, 7);
            match (kind, suffix.as_slice(), &surface.geometry) {
                (0x25, _, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone))) => {
                    assert_eq!(<[f64; 3]>::from(cone.origin().get()), [4.0, -2.0, 3.0]);
                    assert_eq!(cone.half_angle().get(), 0.5);
                }
                (_, [0.0, _], SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere))) => {
                    assert_eq!(<[f64; 3]>::from(sphere.center().get()), [4.0, -2.0, 3.0]);
                    assert_eq!(sphere.radius().get(), 0.5);
                }
                (_, _, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus))) => {
                    assert_eq!(<[f64; 3]>::from(torus.center().get()), [4.0, -2.0, 3.0]);
                    assert_eq!(torus.major_radius().get(), 2.0);
                    assert_eq!(torus.minor_radius().get(), 0.5);
                }
                _ => panic!("stored revolved carrier"),
            }
            assert_eq!(
                result
                    .report()
                    .losses
                    .iter()
                    .filter(|loss| {
                        loss.code == CreoLossCode::RevolvedRowExtentAssumed.kind()
                            && loss.entity.as_deref() == Some(surface.id.as_str())
                    })
                    .count(),
                usize::from(shorten)
            );
        }
    }
}

#[test]
fn named_revolved_first_instance_keeps_the_following_counted_row() {
    for (kind, family, envelope, suffix) in [
        (
            0x25,
            "cone",
            cone_envelope(false),
            vec![("half_angle", 0.5)],
        ),
        (
            0x26,
            "torus",
            torus_envelope(2.0),
            vec![("radius1", 2.0), ("radius2", 0.5)],
        ),
        (
            0x26,
            "torus",
            torus_envelope(0.0),
            vec![("radius1", 0.0), ("radius2", 0.5)],
        ),
    ] {
        let mut payload = b"srf_array\0\xf8\x02".to_vec();
        payload.extend_from_slice(&[7, kind, 4, 1, 0, 0]);
        payload.extend(scalars(envelope));
        payload.extend_from_slice(&[0xf7, 28]);
        payload.extend_from_slice(&[0xe0, 0]);
        payload.extend_from_slice(format!("srf_prim_ptr({family})\0").as_bytes());
        for (name, value) in &suffix {
            payload.extend_from_slice(b"\xe0\x01");
            payload.extend_from_slice(name.as_bytes());
            payload.push(0);
            payload.extend(scalars([*value]));
        }
        payload.extend_from_slice(b"\xe0\x02local_sys\0\xf9\x04\x03");
        payload.extend(scalars(FRAME));
        payload.extend_from_slice(&[0xf1, 0xf7, 28, 0xe3]);
        payload.extend_from_slice(&[8, 0x26, 4, 1, 0, 0]);
        payload.extend(body(torus_envelope(2.0), FRAME, &[2.0, 0.5]));
        payload.extend_from_slice(b"crv_array\0\xf8\0");
        let scan = scan_visibgeom(payload.clone());
        assert_eq!(
            scan.surfaces
                .rows
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            [7, 8]
        );
        let result = decode_prt(&build_prt("c", &[("ND:0:VisibGeom:0", payload)]));
        for id in [7, 8] {
            assert!(matches!(
                visible_surface(&result.ir().geometry.surfaces, id).geometry,
                SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Cone(_)
                        | SolvedSurfaceGeometry::Torus(_)
                        | SolvedSurfaceGeometry::Sphere(_)
                )
            ));
        }
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != CreoLossCode::RevolvedRowExtentAssumed.kind()));
    }
}

#[test]
fn a_close_byte_inside_a_frame_scalar_does_not_end_the_named_local_system() {
    assert_eq!(0.6_f64.to_be_bytes().get(1), Some(&0xe3));
    let frame = [1.0, 0.0, 0.0, 0.0, 0.8, -0.6, 0.0, 0.6, 0.8, 4.0, -2.0, 3.0];
    let mut envelope = torus_envelope(0.0);
    for (slot, value) in [(4, 3.5), (5, -2.5), (6, 2.5), (7, 4.5), (8, -1.5), (9, 3.5)] {
        *envelope.get_mut(slot).expect("corner") = value;
    }
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x26, 4, 1, 0, 0]);
    payload.extend(scalars(envelope));
    payload.extend_from_slice(&[0xf7, 28]);
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(torus)\0");
    for (name, value) in [("radius1", 0.0), ("radius2", 0.5)] {
        payload.extend_from_slice(b"\xe0\x01");
        payload.extend_from_slice(name.as_bytes());
        payload.push(0);
        payload.extend(scalars([value]));
    }
    payload.extend_from_slice(b"\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend(scalars(frame));
    payload.extend_from_slice(&[0xf1, 0xf7, 28, 0xe3]);
    payload.extend_from_slice(&[8, 0x26, 4, 1, 0, 0]);
    payload.extend(body(torus_envelope(2.0), FRAME, &[2.0, 0.5]));
    payload.extend_from_slice(b"crv_array\0\xf8\0");
    let result = decode_prt(&build_prt("c", &[("ND:0:VisibGeom:0", payload)]));
    let surfaces = &result.ir().geometry.surfaces;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sphere)) =
        &visible_surface(surfaces, 7).geometry
    else {
        panic!("named sphere");
    };
    assert_eq!(<[f64; 3]>::from(sphere.center().get()), [4.0, -2.0, 3.0]);
    assert_eq!(sphere.radius().get(), 0.5);
    assert!(matches!(
        visible_surface(surfaces, 8).geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
    ));
}
