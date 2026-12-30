// SPDX-License-Identifier: Apache-2.0

use crate::surface::complete_surface_array_bounds;
use crate::surface::first_prototype_block_close;
use crate::surface::rows;

/// Three counted rows. The first owns a plane prototype whose last named field
/// is `local_sys`. Two positional rows follow the prototype close.
fn frame_with_plane_prototype(local_system: &[u8], reference: u8) -> Vec<u8> {
    [
        b"srf_array\0\xf8\x03\x81\x13\x22\x29\x01\x00\x81\x14\x18\xe6\x18\xe7\x05".as_slice(),
        b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
        local_system,
        &[0xf1, 0xf7, reference, 0xe3],
        b"\x18\xe6\xe1\xf5\x96\x92\x62\xe3",
        b"\x81\x14\x24\x29\x01\x00\x81\x15\x18\xe6\xe1\xf5\x96\x92\x62\xe3",
        b"\x81\x15\x24\x29\x01\x00\x00\x18\xe6\xe1\xf5\x96\x92\x62",
        b"crv_array\0",
    ]
    .concat()
}

fn row_ids(payload: &[u8]) -> Vec<u32> {
    rows(payload).iter().map(|row| row.id).collect()
}

// The byte `e0` that ends the last scalar in these fields is also the head of a
// named record. A token walk from there passes the close and the next row head.

#[test]
fn rows_after_a_read_last_prototype_field_stay_rows() {
    let local_system = b"\x10\x18\xe5\x0f\x18\xe5\x10\x18\x48\x37\xc0\xa2\x0e\x56\x04\x18\x10\xe0";
    let payload = frame_with_plane_prototype(local_system, 0x0f);
    assert_eq!(row_ids(&payload), [0x113, 0x114, 0x115]);
    assert_eq!(complete_surface_array_bounds(&payload).len(), 1);
}

#[test]
fn rows_after_an_unread_last_prototype_field_stay_rows() {
    // The field declares twelve slots and states fewer before the block close.
    let payload = frame_with_plane_prototype(b"\x10\x18\xe0", 0x0f);
    assert_eq!(row_ids(&payload), [0x113, 0x114, 0x115]);
}

#[test]
fn a_zero_reference_does_not_close_a_prototype_block() {
    let body = b"\x10\xf1\xf7\x00\xe3\x18\xf1\xf7\x0f\xe3\x18";
    assert_eq!(first_prototype_block_close(body), Some(6));
    assert_eq!(first_prototype_block_close(&body[..6]), None);
}

fn with_decode_ctx<T>(
    payload: &[u8],
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> Result<T, cadmpeg_core::CodecError>,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        payload,
        &cadmpeg_core::decode::DecodePolicy::service(),
        run,
    )
    .expect("decode context")
}

#[test]
fn grouped_frame_local_system_decodes_lattice_tokens_and_rejects_bad_frames() {
    // Column-major 90-degree Z-axis rotation using 0x19 (+~0), 0x32 (-~0), 0x10, 0x0f, 0x18, 0xe5,
    // and origin (-3.0, 2.0, 0.0) using 0x4a (negative >=2, 6-byte payload), 0x2d (positive >=2), 0x18.
    let mut body = vec![0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07];
    body.extend_from_slice(&[0x10, 0x18, 0x0f]);
    body.extend_from_slice(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]);
    body.extend_from_slice(&[0x18, 0xe5, 0x0f]);
    body.extend_from_slice(&[0x4a, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]); // -3.0 (c008000000000000)
    body.extend_from_slice(&[0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // +2.0 (4000000000000000)
    body.push(0x18);
    let (values, end) =
        crate::scalar::decode_grouped_frame_local_system_prefix(&body).expect("grouped frame");
    assert_eq!(end, body.len());
    let slots = values.get();
    assert!((slots[0] - 6.123_233_995_736_766e-17).abs() < 1e-30);
    assert_eq!(slots[1], -1.0);
    assert_eq!(slots[3], 1.0);
    assert_eq!(slots[8], 1.0);
    assert_eq!(slots[9], -3.0);
    assert_eq!(slots[10], 2.0);
    assert_eq!(slots[11], 0.0);

    // Mirrored frame must be rejected.
    let mut mirrored = body.clone();
    mirrored[8] = 0x0f; // flip slot 1 from -1.0 to +1.0 -> det = -1
    assert!(crate::scalar::decode_grouped_frame_local_system_prefix(&mirrored).is_none());

    // Frame with no grouped lattice token stays on the legacy sequential decoder.
    let identity = [0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5];
    assert!(crate::scalar::decode_grouped_frame_local_system_prefix(&identity).is_none());
}

#[test]
fn grouped_frame_local_system_with_f2_close_and_e3_mantissa_decodes_in_prototype() {
    // 1) tab_cyl prototype with grouped-lattice local_sys ending in f2 f7 0e e1.
    let mut payload = b"srf_array\0\xf8\x01\x07\x2c\x04\x01\x00\x00".to_vec();
    payload
        .extend_from_slice(b"\xe0\x00srf_prim_ptr(tab_cyl)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]);
    payload.extend_from_slice(&[0x10, 0x18, 0x0f]);
    payload.extend_from_slice(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]);
    payload.extend_from_slice(&[0x18, 0xe5, 0x0f]);
    payload.extend_from_slice(&[0x2f, 0x69, 0x00, 0x48, 0x67, 0x20, 0x18]);
    payload.extend_from_slice(&[0xf2, 0xf7, 0x0e, 0xe1]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let local_sys = records
        .iter()
        .find(|record| record.family.name() == "tab_cyl")
        .and_then(|record| record.field("local_sys"))
        .expect("tab_cyl local_sys");
    let slots = local_sys
        .value
        .local_system_slots()
        .expect("decoded 12 slots");
    assert_eq!(slots[9], 200.0);
    assert_eq!(slots[10], -185.0);

    // 2) torus prototype with 0x1b lattice token and an 0xe3 byte inside a later float mantissa.
    let mut torus_payload = b"srf_array\0\xf8\x01\x07\x26\x04\x01\x00\x00".to_vec();
    torus_payload
        .extend_from_slice(b"\xe0\x00srf_prim_ptr(torus)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    // Identity rotation with slot 1 = 0x1b 0x00 0x00 (~1.08e-19),
    // and origin slot 9 = 0x2d with an 0xe3 mantissa byte (2.0 + eps).
    torus_payload.extend_from_slice(&[0x0f, 0x1b, 0x00, 0x00, 0x18]);
    torus_payload.extend_from_slice(&[0x18, 0x0f, 0x18]);
    torus_payload.extend_from_slice(&[0x18, 0x18, 0x0f]);
    torus_payload.extend_from_slice(&[0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe3, 0x00]);
    torus_payload.extend_from_slice(&[0x18, 0x18, 0xe1]);
    torus_payload.extend_from_slice(b"crv_array\0\xf8\x00");
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&torus_payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &torus_payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let slots = records
        .iter()
        .find(|record| record.family.name() == "torus")
        .and_then(|record| record.field("local_sys"))
        .and_then(|field| field.value.local_system_slots())
        .expect("torus local_sys with 0xe3 mantissa byte");
    assert!((slots[9] - f64::from_bits(0x4000_0000_0000_e300)).abs() < 1e-15);
}

#[test]
fn spline_params_decode_zero_before_dict_constant_override_and_block_close() {
    let mut payload = b"srf_array\0\xf8\x01\x07\x28\x04\x01\x00\x00".to_vec();
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(splsrf)\0\xe3");
    // u_params: f8 03, 0x18 (0.0) immediately before 0x6b (dict 0x3fe0 = 0.5), then 0x0f (1.0).
    payload.extend_from_slice(b"\xe0\x02u_params\0\xf8\x03\x18\x6b\x00\x00\x00\x00\x00\x00\x0f");
    // v_params: f8 02, 0x6b (0.5), 0x00 0x12 0x08 (FRAC_PI_2 with last byte 0x08), close f1 f7 10.
    payload.extend_from_slice(
        b"\xe0\x02v_params\0\xf8\x02\x6b\x00\x00\x00\x00\x00\x00\x00\x12\x08\xf1\xf7\x10",
    );
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let splsrf = records
        .iter()
        .find(|record| record.family.name() == "splsrf")
        .expect("splsrf prototype");
    let u = match &splsrf.field("u_params").expect("u_params").value {
        crate::surface::SurfaceNamedValue::CountedScalarArray(array) => array.values(),
        other => panic!("expected CountedScalarArray for u_params, got {other:?}"),
    };
    assert_eq!(u.len(), 3);
    assert_eq!(u[0], Some(0.0));
    assert_eq!(u[1], Some(0.5));
    assert_eq!(u[2], Some(1.0));
    let v = match &splsrf.field("v_params").expect("v_params").value {
        crate::surface::SurfaceNamedValue::CountedScalarArray(array) => array.values(),
        other => panic!("expected CountedScalarArray for v_params, got {other:?}"),
    };
    assert_eq!(v.len(), 2);
    assert_eq!(v[0], Some(0.5));
    let mut expected_half_pi = std::f64::consts::FRAC_PI_2.to_be_bytes();
    expected_half_pi[7] = 0x08;
    assert_eq!(v[1], Some(f64::from_be_bytes(expected_half_pi)));
}

#[test]
fn end_tangts_decodes_grouped_frame_lattice_including_negative_signs() {
    let mut payload = b"srf_array\0\xf8\x01\x07\x2a\x04\x01\x00\x00".to_vec();
    payload.extend_from_slice(
        b"\xe0\x00srf_prim_ptr(ruled_srf)\0\xe3\xe0\x02end_tangts\0\xf9\x02\x03",
    );
    // [0.0, -2.0 (0x46 -> 0xc0), +tiny (0x22 -> 0x3d var 4), 0.0, +2.0 (0x2d -> 0x40), -tiny (0x37 -> 0xbd var 0)]
    payload.push(0x18);
    payload.extend_from_slice(&[0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    payload.extend_from_slice(&[0x22, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]);
    payload.push(0x18);
    payload.extend_from_slice(&[0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    payload.extend_from_slice(&[0x37, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01]);
    payload.extend_from_slice(b"\xe3crv_array\0\xf8\x00");

    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let values = match &records
        .iter()
        .find(|record| record.family.name() == "ruled_srf")
        .expect("ruled_srf prototype")
        .field("end_tangts")
        .expect("end_tangts")
        .value
    {
        crate::surface::SurfaceNamedValue::ScalarArray(array) => array.values(),
        other => panic!("expected ScalarArray for end_tangts, got {other:?}"),
    };
    assert_eq!(values[0], Some(0.0));
    assert_eq!(values[1], Some(-2.0));
    assert_eq!(values[3], Some(0.0));
    assert_eq!(values[4], Some(2.0));
    assert!(values[2].is_some_and(|v| v > 0.0 && v < 1e-10));
    assert!(values[5].is_some_and(|v| v < 0.0 && v > -1e-10));
}

#[test]
fn splsrf_prototype_uses_frame_scalar_signs_and_dict_heads() {
    let mut payload = b"srf_array\0\xf8\x01\x07\x28\x04\x01\x00\x00".to_vec();
    payload.extend_from_slice(b"\xe0\x00srf_prim_ptr(splsrf)\0\xe3");
    // 2x2 grid: 4 points (12 scalars). Includes 0x2d (+>=2), 0x46 (-<=-2), 0x31 (+>=2, 7B),
    // 0xb9 (dict 0xbfe6 -> negative sub-unit), and 0x0f (1.0).
    payload.extend_from_slice(b"\xe0\x02i_points\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // +2.0
    payload.extend_from_slice(&[0xb9, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // -0.6875 (bfe6...)
    payload.extend_from_slice(&[0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // -2.0
    payload.extend_from_slice(&[0x0f, 0x18, 0xe4]); // 1.0, 0.0, 0.0
    payload.extend_from_slice(&[0x18, 0x0f, 0x18]); // 0.0, 1.0, 0.0
    payload.extend_from_slice(&[0x18, 0x18, 0x0f]); // 0.0, 0.0, 1.0
    payload.extend_from_slice(b"\xe0\x02end_u_tangts\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x31, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // +2.0 (7B form)
    payload.extend_from_slice(&[0x18, 0xe6, 0x18, 0xe6, 0x18, 0xe5]); // remaining 11 zeros (4+4+3)
    payload.extend_from_slice(b"\xe0\x02end_v_tangts\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x00, 0x0b, 0x00]); // 0.06 with last byte 0x00
    payload.extend_from_slice(&[0x18, 0xe6, 0x18, 0xe6, 0x18, 0xe5]); // remaining 11 zeros (4+4+3)
    payload.extend_from_slice(b"\xe0\x02end_uv_deriv\0\xf9\x04\x03");
    payload.extend_from_slice(&[0x18, 0xe6, 0x18, 0xe6, 0x18, 0xe6]); // 12 zeros
    payload.extend_from_slice(b"\xe0\x02u_params\0\xf8\x02\x18\x0f");
    payload.extend_from_slice(b"\xe0\x02v_params\0\xf8\x02\x18\x0f");
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let splsrf = records
        .iter()
        .find(|record| record.family.name() == "splsrf")
        .expect("splsrf prototype");
    let pts = match &splsrf.field("i_points").expect("i_points").value {
        crate::surface::SurfaceNamedValue::ScalarArray(array) => array.values(),
        other => panic!("expected ScalarArray for i_points, got {other:?}"),
    };
    assert_eq!(pts[0], Some(2.0));
    assert_eq!(pts[1], Some(-0.6875));
    assert_eq!(pts[2], Some(-2.0));
    let eu = match &splsrf.field("end_u_tangts").expect("end_u_tangts").value {
        crate::surface::SurfaceNamedValue::ScalarArray(array) => array.values(),
        other => panic!("expected ScalarArray for end_u_tangts, got {other:?}"),
    };
    assert_eq!(eu[0], Some(2.0));
    let ev = match &splsrf.field("end_v_tangts").expect("end_v_tangts").value {
        crate::surface::SurfaceNamedValue::ScalarArray(array) => array.values(),
        other => panic!("expected ScalarArray for end_v_tangts, got {other:?}"),
    };
    let mut expected_006 = 0.06_f64.to_be_bytes();
    expected_006[7] = 0x00;
    assert_eq!(ev[0], Some(f64::from_be_bytes(expected_006)));
    let u = match &splsrf.field("u_params").expect("u_params").value {
        crate::surface::SurfaceNamedValue::CountedScalarArray(array) => array.values(),
        other => panic!("expected CountedScalarArray for u_params, got {other:?}"),
    };
    assert_eq!(u, [Some(0.0), Some(1.0)]);
}

#[test]
fn prototype_envlp_keeps_e3_mantissa_and_decodes_quarter_constant() {
    let mut plane_payload = b"srf_array\0\xf8\x01\x07\x22\x04\x01\x00\x00".to_vec();
    plane_payload
        .extend_from_slice(b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02envlp\0\xf9\x02\x02");
    // [-2.0 (0x46), -3.0 (0x4a), 0.25 (0x0d), d7 mantissa ending in 0xe3]
    plane_payload.extend_from_slice(&[0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    plane_payload.extend_from_slice(&[0x4a, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]);
    plane_payload.push(0x0d);
    plane_payload.extend_from_slice(&[0xd7, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe3]);
    plane_payload.extend_from_slice(b"\xe0\x02next_cntr_ptr\0\xf1crv_array\0\xf8\x00");

    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let records = with_decode_ctx(&plane_payload, |ctx| {
        crate::surface::named_prototype_records(ctx, &plane_payload, &mut refusals)
    });
    assert!(refusals.take_records().is_empty());
    let envlp = match &records
        .iter()
        .find(|record| record.family.name() == "plane")
        .expect("plane prototype")
        .field("envlp")
        .expect("envlp")
        .value
    {
        crate::surface::SurfaceNamedValue::ScalarArray(array) => array.values(),
        other => panic!("expected ScalarArray for envlp, got {other:?}"),
    };
    assert_eq!(envlp[0], Some(-2.0));
    assert_eq!(envlp[1], Some(-3.0));
    assert_eq!(envlp[2], Some(0.25));
    assert_eq!(envlp[3], Some(f64::from_bits(0xc005_0000_0000_00e3)));
}
