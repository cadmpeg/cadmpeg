// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::wire;

use crate::test_support::build_prt;
use crate::test_support::scan_visibgeom;
use crate::test_support::visibgeom_payload;

use crate::container::{self};
use crate::surface::TorusRadius2Encoding;

#[test]
fn torus_parameter_trailer_retains_tagged_radius_overrides() {
    let cases = [
        (
            vec![
                0x18, 0x0d, 0x41, 0xcf, 0xff, 0xff, 0xff, 0xe5, 0x79, 0x7b, 0x0e, 0x29, 0xdf, 0xff,
            ],
            0.249_999_999_951_747_04,
            0.249_999_999_951_747_04,
            TorusRadius2Encoding::Direct,
        ),
        (
            vec![
                0x18, 0x0d, 0x2a, 0xe8, 0x00, 0x00, 0x0e, 0x01, 0x29, 0xdf, 0xff,
            ],
            0.250_000_000_000_000_06,
            0.75,
            TorusRadius2Encoding::OuterRingDifference,
        ),
    ];
    for (body, expected_radius2, stored_radial_scalar, expected_encoding) in cases {
        let mut payload = visibgeom_payload(1, 0);
        payload.extend_from_slice(&[7, 0x26, 4, 0x01, 0, 0]);
        payload.extend_from_slice(&body);
        payload.push(0xe3);
        let data = build_prt("c", &[("VisibGeom", payload)]);
        let scan = container::scan_bytes_ok(data.clone());

        let overrides = scan.surfaces.parameters[0]
            .torus_radius_overrides()
            .expect("tagged torus radius overrides");
        assert_eq!(overrides.radius1, 0.499_999_999_999_999_94);
        assert_eq!(overrides.radius2, expected_radius2);
        assert_eq!(overrides.radius2_encoding, expected_encoding);
        assert_eq!(overrides.offset, 0);
        assert_eq!(
            scan.surfaces.parameters[0].scalar_values(),
            [stored_radial_scalar, 0.499_999_999_999_999_94]
        );
        assert!(crate::surface::SurfaceParameterRecord {
            carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
                crate::surface::SurfaceKind::Cylinder
            ),
            ..scan.surfaces.parameters[0].clone()
        }
        .torus_radius_overrides()
        .is_none());

        let result = crate::test_support::decode_prt(&data);
        let native =
            &result.ir().native.namespace_any("creo").unwrap().arenas()["surface_parameters"][0];
        assert_eq!(
            native.fields().unwrap()["torus_radius_overrides"]["radius1"],
            0.499_999_999_999_999_94
        );
        assert_eq!(
            native.fields().unwrap()["torus_radius_overrides"]["radius2"],
            expected_radius2
        );
        assert_eq!(
            native.fields().unwrap()["torus_radius_overrides"]["radius2_encoding"],
            match expected_encoding {
                TorusRadius2Encoding::Direct => "direct",
                TorusRadius2Encoding::OuterRingDifference => "outer_ring_difference",
            }
        );
        assert_eq!(
            wire::coverage(result.report())
                .get("decoded_torus_radius_override_count")
                .copied(),
            Some(1)
        );
        assert_eq!(
            wire::coverage(result.report())
                .get("decoded_torus_outline_extent_count")
                .copied(),
            Some(0)
        );
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CreoLossCode::CarrierTorusParameterRetention.kind()
                && loss
                    .message
                    .contains("Retained 1 tagged type-26 radius override(s)")
        }));
    }
}

#[test]
fn surface_prototype_field_rejects_duplicate_names() {
    let mut payload = visibgeom_payload(0, 0);
    payload.extend_from_slice(b"srf_prim_ptr(cylinder)\0");
    payload.extend_from_slice(b"\xe0\x01radius\0\xe4");
    payload.extend_from_slice(b"\xe0\x01radius\0\xe4");
    payload.extend_from_slice(b"\xe0\x00tan_spline\0");

    let scan = scan_visibgeom(payload);
    let prototype = &scan.surfaces.prototype_records[0];

    assert_eq!(
        prototype
            .parameters
            .iter()
            .filter(|field| field.name == "radius")
            .count(),
        2
    );
    assert!(prototype.field("radius").is_none());
}
