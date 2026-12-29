// SPDX-License-Identifier: Apache-2.0
//! Named first cone rows whose envelope scalars hide the prototype header from
//! the partial row lanes.

use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::surface::SurfaceBodyBoundary;
use crate::test_support::build_prt;
use crate::test_support::revolved_rows::scalars;

/// `d8 8f c3 0a 88 2a 80` in the frame-slot lane. The generic row lane has no
/// `d8` token, and its `8f` token takes the `e0` that follows this scalar.
const LAST_SCALAR: [u8; 7] = [0xd8, 0x8f, 0xc3, 0x0a, 0x88, 0x2a, 0x80];
const LAST_VALUE: f64 = f64::from_bits(0xc006_8fc3_0a88_2a80);
/// `3f e9 21 fb 54 44 2d 18`, a quarter of pi.
const HALF_ANGLE: [u8; 7] = [0x74, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x18];

const EPS_CONE_MM: f64 = 1.0e-9;

struct NamedCone {
    payload: Vec<u8>,
    envelope: Vec<u8>,
    origin: [f64; 3],
}

fn named_cone(outline_shift: f64) -> NamedCone {
    let radius = 2.0 * std::f64::consts::FRAC_PI_4.tan();
    let origin = [4.0, -2.0, LAST_VALUE + radius];
    let [x, y, z] = origin;
    let mut envelope = scalars([
        0.0,
        0.0,
        std::f64::consts::TAU,
        2.0,
        x - radius,
        y + outline_shift,
        z + radius,
        x + radius,
        y + 2.0,
    ]);
    envelope.extend_from_slice(&LAST_SCALAR);
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x25, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&envelope);
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(cone)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend(scalars([
        0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, x, y, z,
    ]));
    payload.extend_from_slice(b"\xe0\x02half_angle\0");
    payload.extend_from_slice(&HALF_ANGLE);
    payload.extend_from_slice(&[0xf1, 0xf7, 0x0f, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    NamedCone {
        payload,
        envelope,
        origin,
    }
}

#[test]
fn a_named_cone_envelope_ends_before_its_prototype_header() {
    let cone = named_cone(0.0);
    let data = build_prt("c", &[("ND:0:VisibGeom:0", cone.payload)]);
    let scan = crate::container::scan_bytes_ok(data.clone());
    let [parameter] = scan.surfaces.parameters.as_slice() else {
        panic!("one cone row");
    };
    assert_eq!(parameter.body, cone.envelope);
    assert_eq!(parameter.boundary, SurfaceBodyBoundary::NamedRecord);
    let [prototype] = scan.surfaces.prototype_records.as_slice() else {
        panic!("one cone prototype");
    };
    assert!(
        crate::surface::revolution::complete_rows::named_cone(Some(parameter), prototype).is_some()
    );

    let result = crate::test_support::decode_prt(&data);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str().ends_with("#7"))
        .expect("cone carrier");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(carrier)) = &surface.geometry else {
        panic!("cone");
    };
    let origin = <[f64; 3]>::from(carrier.origin().get());
    for (read, stored) in origin.into_iter().zip(cone.origin) {
        assert!((read - stored).abs() <= EPS_CONE_MM);
    }
    assert!((carrier.half_angle().get() - std::f64::consts::FRAC_PI_4).abs() <= EPS_CONE_MM);
}

#[test]
fn a_named_cone_with_a_foreign_outline_is_not_a_complete_row() {
    let cone = named_cone(-1.0);
    let data = build_prt("c", &[("ND:0:VisibGeom:0", cone.payload)]);
    let scan = crate::container::scan_bytes_ok(data);
    let ([parameter], [prototype]) = (
        scan.surfaces.parameters.as_slice(),
        scan.surfaces.prototype_records.as_slice(),
    ) else {
        panic!("one named cone");
    };
    assert_eq!(parameter.body, cone.envelope);
    assert!(
        crate::surface::revolution::complete_rows::named_cone(Some(parameter), prototype).is_none()
    );
}
