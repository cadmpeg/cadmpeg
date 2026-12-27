// SPDX-License-Identifier: Apache-2.0
use crate::axis::Axis;

use crate::test_support::test_design as design;

use super::{named_plane, planes, DatumPlane, DatumPlaneRecord, EPS_DATUM_COORDINATE_AGREEMENT};

fn ieee8(value: f64) -> Vec<u8> {
    let mut raw = value.to_be_bytes();
    raw[0] = if value.is_sign_negative() { 0x2d } else { 0x46 };
    raw.to_vec()
}

#[test]
fn decode_withholds_competing_standalone_datum_planes() {
    let mut row = vec![4, 0x22, 4, 1, 1, 0];
    row.extend([0x0f; 4]);
    for value in [2.0_f64, 0.0, 3.0, -2.0, 0.0, -3.0] {
        if value == 0.0 {
            row.push(0x0f);
        } else {
            let mut bytes = value.to_be_bytes();
            bytes[0] = if value.is_sign_negative() { 0x2d } else { 0x46 };
            row.extend(bytes);
        }
    }
    let mut datum = b"srf_array\0\xf8\x02".to_vec();
    datum.extend(row.clone());
    datum.extend(row);
    let result = crate::test_support::decode_section("ActDatums", datum);
    assert!(result.ir().design.features.is_empty());
    assert_eq!(
        result
            .ir()
            .native
            .namespace_any("creo")
            .unwrap()
            .arenas()
            .get("datum_planes")
            .map_or(0, Vec::len),
        0
    );
}

#[test]
fn decode_retains_named_datum_plane_with_unresolved_placement() {
    let result = crate::test_support::decode_section("MdlStatus", b"Datum Plane id 4\0".to_vec());
    let feature = design::feature(result.ir(), 4);

    assert_eq!(design::datum_plane(feature), None);
}

#[test]
fn preserves_distinct_held_coordinates_within_plane_tolerance() {
    let opposite = 2.0 + EPS_DATUM_COORDINATE_AGREEMENT;
    for (axis, corners) in [
        (Axis::X, [[2.0, 3.0, 4.0], [opposite, -3.0, -4.0]]),
        (Axis::Y, [[3.0, 2.0, 4.0], [-3.0, opposite, -4.0]]),
        (Axis::Z, [[3.0, 4.0, 2.0], [-3.0, -4.0, opposite]]),
    ] {
        let mut positional = b"srf_array\0\xf8\x01".to_vec();
        positional.extend([4, 0x22, 1, 1, 1, 0]);
        positional.extend([0x0f; 4]);
        let mut named = b"\xe0\x01geom_id\0\x04\xe0\x01feat_id\0\x01outline\0\xf9\x02\x03".to_vec();
        for coordinate in corners.into_iter().flatten() {
            positional.extend(ieee8(coordinate));
            named.extend(ieee8(coordinate));
        }
        let expected = corners.map(|corner| corner.map(Some));
        let positional = planes(&positional, &mut Vec::new())
            .pop()
            .expect("positional datum plane");
        let named = named_plane(&named).expect("named datum plane");
        for plane in [positional, named] {
            assert_eq!(
                plane.plane(),
                DatumPlane::new(axis, 2.0).expect("valid datum fixture")
            );
            assert_eq!(plane.corners(), expected);
        }
    }
}

#[test]
fn datum_plane_constructor_rejects_nonfinite_coordinates() {
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(DatumPlane::new(Axis::X, value).is_none());
        let plane = DatumPlane::new(Axis::X, 0.0).expect("finite plane");
        assert!(DatumPlaneRecord::new(1, 1, plane, value, [[None; 2]; 2], 0).is_none());
        assert!(
            DatumPlaneRecord::new(1, 1, plane, 0.0, [[Some(value), None], [None; 2]], 0).is_none()
        );
    }
}

#[test]
fn datum_outline_constructor_requires_one_plane() {
    let plane = DatumPlane::new(Axis::X, 0.0).expect("finite plane");
    assert!(DatumPlaneRecord::new(1, 1, plane, 1.0, [[None; 2]; 2], 0).is_none());
    let outline = DatumPlaneRecord::new(
        1,
        1,
        plane,
        0.0,
        [[Some(1.0), Some(2.0)], [Some(3.0), None]],
        0,
    )
    .expect("same plane");
    assert_eq!(
        outline.corners(),
        [
            [Some(0.0), Some(1.0), Some(2.0)],
            [Some(0.0), Some(3.0), None]
        ]
    );
}

#[test]
fn unreadable_datum_plane_row_reports_loss() {
    let mut datum = b"srf_array\0\xf8\x01".to_vec();
    datum.extend([4, 0x22, 1, 1, 1, 0]);
    datum.extend([0x0f; 4]);
    for value in [2.0_f64, 0.0, 3.0, 5.0, 0.0, -3.0] {
        if value == 0.0 {
            datum.push(0x0f);
        } else {
            datum.extend(ieee8(value));
        }
    }
    let result = crate::test_support::decode_section("ActDatums", datum);
    let code = crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind();
    assert!(
        result.report().losses.iter().any(|loss| loss.code == code),
        "expected PlaneEnvelopeUnresolved loss, got {:?}",
        result.report().losses
    );
}

#[test]
fn positional_datum_plane_decodes_in_lane_cached_scalar() {
    let mut positional = b"srf_array\0\xf8\x01".to_vec();
    positional.extend([4, 0x22, 1, 1, 1, 0]);
    positional.extend([0x0f; 4]);
    positional.extend(ieee8(2.0));
    positional.push(0x0f);
    positional.extend(ieee8(3.0));
    positional.extend([0x18, 0x00]);
    positional.push(0x0f);
    positional.extend(ieee8(-3.0));
    let plane = planes(&positional, &mut Vec::new())
        .pop()
        .expect("positional datum plane with 0x18 in-lane scalar");
    assert_eq!(
        plane.plane(),
        DatumPlane::new(Axis::X, 2.0).expect("valid datum fixture")
    );
}
