// SPDX-License-Identifier: Apache-2.0

use super::cross_section_parameter_records;
use super::named_prototype_records;
use super::parameter_records;
use super::plane_local_systems_for_rows;
use super::positional_spline_replay_body_end;
use super::positional_spline_replay_prototype;
use crate::scalar;
use crate::surface::complete_surface_array_bounds;
use crate::surface::contour_records_for_rows;
use crate::surface::counted_parameter_scalar_slots;
use crate::surface::counted_row_bounds;
use crate::surface::cross_section_rows;
use crate::surface::cylinder_frame_readers::decode_compound_local_system_cylinder_frame;
use crate::surface::decode_positional_spline_replay;
use crate::surface::decode_tabulated_cylinder_frame;
use crate::surface::paired_short_second_coordinate;
use crate::surface::plane_envelopes_for_rows;
use crate::surface::prototype_count;
use crate::surface::row_prefix::positional_body_start;
use crate::surface::rows;
use crate::surface::scalar_tokens;
use crate::surface::spline_replay_shape;
use crate::surface::surface_body_compound_close;
use crate::surface::unique_surface_parameter;
use crate::surface::unique_surface_row;
use crate::surface::ScalarBodyRefusal;
use crate::surface::SurfaceBodyBoundary;
use crate::surface::SurfaceKind;
use crate::surface::SurfaceNamedValue;
use crate::surface::SurfacePrototypeFamily;
use crate::surface::SurfaceRow;
use crate::surface::TabulatedCylinderFrame;

#[test]
fn unknown_prototype_family_keeps_its_name() {
    let payload = b"srf_prim_ptr(foobar)\0";
    let frames = crate::surface::named_prototype_frames(payload);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].family.name(), "foobar");
}

#[test]
fn lossy_prototype_family_formatter_preserves_utf8_replacement() {
    let raw = b"a\xff\xf0\x9f\x92z";
    assert_eq!(
        format!("{}", crate::surface::LossyPrototypeName(raw)),
        String::from_utf8_lossy(raw)
    );
}

#[test]
fn contour_surface_frames_without_rows_yield_no_records() {
    let payload = b"srf_array\0\xf8\x01";
    let records = crate::decode::with_service_context(|ctx| {
        contour_records_for_rows(ctx, payload, &[], &mut Vec::new())
    })
    .expect("one frame admitted");
    assert!(records.is_empty());
}

#[test]
fn scalar_body_slots_decode_one_unit_token() {
    let body = [0xe4];
    assert_eq!(
        crate::surface::scalar_slots(
            &body,
            1,
            &scalar::ScalarCache::default(),
            &mut ScalarBodyRefusal::default(),
        ),
        Some(vec![Some(1.0)])
    );
}

#[test]
fn scalar_body_invalid_token_is_refused() {
    let body = [0xff];
    assert!(crate::surface::scalar_slots(
        &body,
        1,
        &scalar::ScalarCache::default(),
        &mut ScalarBodyRefusal::default(),
    )
    .is_none());
}

#[test]
fn scalar_body_trailing_token_is_refused() {
    let body = [0xe4, 0xff];
    assert!(crate::surface::scalar_slots(
        &body,
        1,
        &scalar::ScalarCache::default(),
        &mut ScalarBodyRefusal::default(),
    )
    .is_none());
}

#[test]
fn named_spline_slots_decode_one_unit_token() {
    assert_eq!(
        crate::surface::named_spline_scalar_slots(
            &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
            "tangts",
            &[0xe4],
            1,
            &scalar::ScalarCache::default(),
            &mut ScalarBodyRefusal::default(),
        ),
        Some(vec![(Some(1.0), vec![0xe4])])
    );
}

#[test]
fn finds_one_byte_and_two_byte_surface_rows() {
    let payload = [
        7, 0x22, 4, 0x01, 0, 0x80, 0x80, // plane id 7 -> 128
        0x80, 0x80, 0x24, 0x81, 0x01, 0xf6, 0x06, 7,
    ]; // cylinder id 128, feature 257, reversed -> 7
    let decoded = rows(&payload);
    assert_eq!(
        decoded,
        vec![
            SurfaceRow {
                id: 7,
                kind: SurfaceKind::Plane,
                feature_id: 4,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 128,
                offset: 0,
            },
            SurfaceRow {
                id: 128,
                kind: SurfaceKind::Cylinder,
                feature_id: 257,
                reversed: true,
                boundary_type: crate::surface::BoundaryType::Code06,
                next_surface: 7,
                offset: 7,
            },
        ]
    );
    assert_eq!(
        unique_surface_row(&decoded, 7).map(|row| row.offset),
        Some(0)
    );
    let mut duplicate = decoded.clone();
    duplicate.push(decoded[0].clone());
    assert!(unique_surface_row(&duplicate, 7).is_none());
}

#[test]
fn packed_three_byte_row_fields_decode_and_link() {
    // id 20000 = c0 4e 20, feature 17000 = c0 42 68, id 20001 = c0 4e 21.
    let payload = b"srf_array\0\xf8\x02\
        \xc0\x4e\x20\x22\xc0\x42\x68\x01\x00\xc0\x4e\x21\xe3\
        \xc0\x4e\x21\x22\xc0\x42\x68\xf6\x00\x00";
    let decoded = rows(payload);
    let first_offset = b"srf_array\0\xf8\x02".len();
    assert_eq!(
        decoded,
        vec![
            SurfaceRow {
                id: 20_000,
                kind: SurfaceKind::Plane,
                feature_id: 17_000,
                reversed: false,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 20_001,
                offset: first_offset,
            },
            SurfaceRow {
                id: 20_001,
                kind: SurfaceKind::Plane,
                feature_id: 17_000,
                reversed: true,
                boundary_type: crate::surface::BoundaryType::Code00,
                next_surface: 0,
                offset: first_offset + 13,
            },
        ]
    );
    let successor = unique_surface_row(&decoded, decoded[0].next_surface).unwrap();
    assert_eq!(successor.offset, first_offset + 13);
    assert_eq!(
        positional_body_start(payload, &decoded[0]),
        Some(first_offset + 12)
    );
    assert_eq!(complete_surface_array_bounds(payload).len(), 1);
}

#[test]
fn packed_named_row_fields_decode() {
    let payload = b"srf_array\0\xf8\x01\
        \xe0\x01geom_id\0\xc0\x4e\x20\xe0\x01geom_type\0\x22\
        \xe0\x01feat_id\0\xc0\x42\x68\xe0\x01orient\0\x01\
        \xe0\x01boundary_type\0\x00\xe0\x01next_geom_ptr\0\xc0\x4e\x21";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(
        (
            decoded[0].id,
            decoded[0].feature_id,
            decoded[0].next_surface
        ),
        (20_000, 17_000, 20_001)
    );
}

#[test]
fn packed_row_field_requires_its_canonical_range() {
    // c0 00 07 stores 7, which a canonical writer stores in one byte.
    let payload = b"srf_array\0\xf8\x01\x05\x22\xc0\x00\x07\x01\x00\x00";
    assert!(rows(payload).is_empty());
}

#[test]
fn packed_id_needs_a_frame_start_or_row_close() {
    // Row B's two-byte id 81 c5 follows row A's two-byte next pointer 81 c5,
    // and row C's one-byte id 05 follows row B's packed next pointer c0 c5 12.
    let payload = b"srf_array\0\xf8\x03\
        \x81\x00\x22\x05\x01\x00\x81\xc5\
        \x81\xc5\x22\x05\x01\x00\xc0\xc5\x12\
        \x05\x22\x05\x01\x00\x00";
    let decoded = rows(payload);
    let links = decoded
        .iter()
        .map(|row| (row.id, row.next_surface))
        .collect::<Vec<_>>();
    assert_eq!(links, vec![(256, 453), (453, 0xc512), (5, 0)]);
    assert!(unique_surface_row(&decoded, 453).is_some());
}

#[test]
fn packed_id_stays_inside_its_frame() {
    // The frame count 80 c0 ends at c0; c0 81 00 would start before the frame.
    let payload = b"srf_array\0\xf8\x80\xc0\
        \x81\x00\x22\x05\x01\x00\x81\x01\
        \x81\x01\x22\x05\x01\x00\x00";
    let ids = rows(payload).iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![256, 257]);
}

#[test]
fn row_close_anchors_the_shorter_id_before_a_packed_one() {
    // 05 follows a row close; c5 e3 05 does not.
    let payload = b"srf_array\0\xf8\x02\
        \x10\xc5\xe3\x05\x22\x05\x01\x00\x00\
        \xe3\xc0\x4e\x20\x22\x05\x01\x00\x00";
    let ids = rows(payload).iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![5, 20_000]);
}

#[test]
fn unanchored_packed_bytes_add_no_row() {
    let payload = b"srf_array\0\xf8\x01\x05\x22\x04\x01\x00\x00\xd1\xc0\xff\x22\x05\x01\x00\x00";
    let ids = rows(payload).iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![5]);
}

#[test]
fn feature_id_keeps_the_compact_reading_when_the_packed_one_fails() {
    // c5 01 00 is a canonical packed value, but 00 is no orientation byte.
    let payload = b"srf_array\0\xf8\x01\x05\x22\xc5\x01\x00\x00";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].feature_id, 0xc5);
}

#[test]
fn packed_next_pointer_stops_at_the_frame_label() {
    let payload = b"srf_array\0\xf8\x01\x05\x22\x04\x01\x00\xc0\x4ecrv_array\0";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].next_surface, 0xc0);
}

#[test]
fn named_null_next_pointer_keeps_its_row() {
    let payload = b"srf_array\0\xf8\x01\
        \xe0\x01geom_id\0\x05\xe0\x01geom_type\0\x22\
        \xe0\x01feat_id\0\x04\xe0\x01orient\0\x01\
        \xe0\x01boundary_type\0\x00\xe0\x01next_geom_ptr\0\xf6";
    let ids = rows(payload).iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![5]);
}

#[test]
fn accepts_type24_row_with_boundary_type_eight() {
    let payload = b"srf_array\0\xf8\x01\xae\x71\x24\xae\x5a\xf6\x08\0";
    let decoded = rows(payload);

    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, 11_889);
    assert_eq!(decoded[0].kind, SurfaceKind::Cylinder);
    assert_eq!(decoded[0].feature_id, 11_866);
    assert_eq!(decoded[0].boundary_type.code(), 0x08);
}

#[test]
fn positional_spline_replay_uses_the_named_array_extents() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x28, 4, 0x01, 0, 8, 0xe3]);
    payload.extend_from_slice(b"srf_prim_ptr(splsrf)\0");
    payload.extend_from_slice(b"\xe0\x01tan_cond\0\xf8\x02\x03\xe4");
    for name in ["i_points", "end_u_tangts", "end_v_tangts", "end_uv_deriv"] {
        payload.extend_from_slice(&[0xe0, 0x02]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf9\x04\x03");
        payload.extend(std::iter::repeat_n(0x0f, 12));
    }
    for name in ["u_params", "v_params"] {
        payload.extend_from_slice(&[0xe0, 0x01]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf8\x02\x0f\xe4");
    }
    payload.push(0xe3);
    payload.extend_from_slice(&[8, 0x28, 4, 0x01, 0, 0, 0xe3, 0x03, 0xe4]);
    payload.extend(std::iter::repeat_n(0x0f, 48));
    payload.extend_from_slice(&[0x0f, 0xe4, 0x0f, 0xe4, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let decoded_rows = rows(&payload);
    assert_eq!(decoded_rows.len(), 2);
    let later = decoded_rows.iter().find(|row| row.id == 8).unwrap();
    let prototype = positional_spline_replay_prototype(&payload, &decoded_rows, later).unwrap();
    assert_eq!(spline_replay_shape(&prototype).unwrap().point_count, 4);

    let parameters = parameter_records(&payload);
    let later_parameter = unique_surface_parameter(&parameters, 8).unwrap();
    assert_eq!(later_parameter.boundary, SurfaceBodyBoundary::CompoundClose);
    assert!(later_parameter.body.len() > 1);
    let cache = scalar::ScalarCache::from_section(&payload);
    let replay = decode_positional_spline_replay(&later_parameter.body, &prototype, &cache)
        .expect("grid admission")
        .unwrap();
    assert_eq!(replay.points().len(), 4);
    assert_eq!(replay.u_derivatives().len(), 4);
    assert_eq!(replay.v_derivatives().len(), 4);
    assert_eq!(replay.mixed_derivatives().len(), 4);
    assert_eq!(replay.u_parameters(), [0.0, 1.0]);
    assert_eq!(replay.v_parameters(), [0.0, 1.0]);
    let body_start = positional_body_start(&payload, later).unwrap();
    assert_eq!(
        positional_spline_replay_body_end(
            &payload,
            &decoded_rows,
            later,
            body_start,
            payload.len(),
            &cache,
        ),
        Some(later_parameter.body_offset + later_parameter.body.len())
    );
}

#[test]
fn positional_spline_replay_rejects_unordered_parameters_at_grid_admission() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x28, 4, 0x01, 0, 8, 0xe3]);
    payload.extend_from_slice(b"srf_prim_ptr(splsrf)\0");
    payload.extend_from_slice(b"\xe0\x01tan_cond\0\xf8\x02\x03\xe4");
    for name in ["i_points", "end_u_tangts", "end_v_tangts", "end_uv_deriv"] {
        payload.extend_from_slice(&[0xe0, 0x02]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf9\x04\x03");
        payload.extend(std::iter::repeat_n(0x0f, 12));
    }
    for name in ["u_params", "v_params"] {
        payload.extend_from_slice(&[0xe0, 0x01]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf8\x02\x0f\xe4");
    }
    payload.push(0xe3);
    payload.extend_from_slice(&[8, 0x28, 4, 0x01, 0, 0, 0xe3, 0x03, 0xe4]);
    payload.extend(std::iter::repeat_n(0x0f, 48));
    payload.extend_from_slice(&[0x0f, 0xe4, 0x0f, 0xe4, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let decoded_rows = rows(&payload);
    let later = decoded_rows.iter().find(|row| row.id == 8).unwrap();
    let prototype = positional_spline_replay_prototype(&payload, &decoded_rows, later).unwrap();
    let parameters = parameter_records(&payload);
    let later_parameter = unique_surface_parameter(&parameters, 8).unwrap();
    let cache = scalar::ScalarCache::from_section(&payload);
    let mut replay_body = later_parameter.body.clone();
    let u_second = replay_body.len() - 3;
    assert_eq!(replay_body[u_second], 0xe4);
    replay_body[u_second] = 0x0f;
    assert!(
        decode_positional_spline_replay(&replay_body, &prototype, &cache)
            .expect("grid admission")
            .is_none()
    );
}

#[test]
fn cross_section_filters_boundary_one_body_candidate() {
    let payload =
        b"Sld_Xsections\0srf_array\0\xf8\x01\x07\x24\x04\x01\x06\0\x2d\x25\x32\xf6\x01\x01\xe2";

    assert!(rows(payload).is_empty());
    let rows = cross_section_rows(payload);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, 7);
    assert_eq!(rows[0].boundary_type.code(), 0x06);
    let parameters = cross_section_parameter_records(payload);
    assert_eq!(parameters.len(), 1);
    assert_eq!(parameters[0].surface_id, 7);
    assert!(parameters[0]
        .body
        .windows(6)
        .any(|bytes| bytes == b"\x2d\x25\x32\xf6\x01\x01"));
}

#[test]
fn cross_section_plane_envelope_retains_its_namespace_geometry() {
    let payload = b"Sld_Xsections\0srf_array\0\xf8\x01\x07\x22\x04\x01\x06\0\xe4\xe4\xe4\xe4\x0f\x0f\x0f\xe4\x0f\xe4\xe3";

    let envelopes = super::with_decode_ctx(payload, |ctx| {
        crate::surface::cross_section_plane_envelopes(ctx, payload, &mut Vec::new())
    });
    assert_eq!(envelopes.len(), 1);
    let planes = crate::surface::outline_planes(&envelopes);
    assert_eq!(planes.len(), 1);
    assert_eq!(planes[0].surface_id, 7);
    assert_eq!(planes[0].origin, [0.0, 0.0, 0.0]);
    assert_eq!(planes[0].normal(), [0.0, 1.0, 0.0]);
}

#[test]
fn plane_records_end_at_the_next_surface_family() {
    let payload = [
        7, 0x22, 4, 0x01, 0, 0, // plane row
        0xe4, 0xe4, 0xe4, 0xe4, 0x0f, 0x0f, 0x0f, 0xe4, 0x0f, 0xe4, 0xe3, // envelope
        8, 0x24, 4, 0x01, 0, 0, // cylinder row
        0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6, 0xe3,
    ];
    let rows = rows(&payload);

    assert!(matches!(
        rows.as_slice(),
        [
            SurfaceRow {
                kind: SurfaceKind::Plane,
                ..
            },
            SurfaceRow {
                kind: SurfaceKind::Cylinder,
                ..
            }
        ]
    ));
    assert_eq!(
        super::with_decode_ctx(&payload, |ctx| plane_envelopes_for_rows(
            ctx,
            &payload,
            &rows,
            &mut Vec::new(),
            |_| true
        ))
        .len(),
        1
    );
    let mut losses = Vec::new();
    assert!(
        super::with_decode_ctx(&payload, |ctx| plane_envelopes_for_rows(
            ctx,
            &payload,
            &rows,
            &mut losses,
            |_| false
        ))
        .is_empty()
    );
    assert!(losses.is_empty());
    assert!(plane_local_systems_for_rows(&payload, &rows).is_empty());
}

#[test]
fn repeated_scalar_tokens_define_a_complete_axis_normal_cap_envelope() {
    let payload = [
        7, 0x22, 4, 0x01, 0, 0, 0x10, 0xe4, 0x0f, 0xe4, 0x2f, 0, 0, 0x10, 0xe4, 0x2f, 0, 0, 0x0f,
        0xe4, 0xe3,
    ];
    let rows = rows(&payload);
    let envelopes = super::with_decode_ctx(&payload, |ctx| {
        plane_envelopes_for_rows(ctx, &payload, &rows, &mut Vec::new(), |_| true)
    });
    let [envelope] = envelopes.as_slice() else {
        panic!("one retained cap")
    };
    assert_eq!(
        envelope.corner_coordinate_equal,
        [Some(true), Some(false), Some(false)]
    );
    assert!(matches!(
        envelope.envelope,
        crate::surface::PlaneEnvelope::Standard {
            corners_3d: [
                [Some(2.0), Some(-1.0), Some(-1.0)],
                [Some(2.0), Some(1.0), Some(1.0)]
            ],
            ..
        }
    ));
}

#[test]
fn plane_local_system_follows_a_parameter_scalar_containing_a_named_record_header() {
    let payload = [
        7, 0x22, 4, 0x01, 0, 0, // plane row
        0x5b, 0xc1, 0xab, 0x04, 0x64, 0x8d, 0x4f, 0x32, 0xe0, 0x1a, 0x1d, 0xa7, 0x0d, 0x5c, 0x0c,
        0x2d, 0x1b, 0xb6, 0xbb, 0xc4, 0x23, 0x5c, 0xc5, 0xa3, 0x0c, 0xb3, 0xbb, 0x89, 0xf1, 0x2c,
        0xc8, 0x5c, 0x28, 0xf5, 0xc2, 0x8f, 0xd4, 0x2f, 0x31, 0x80, 0xdc, 0xaa, 0xa1, 0x13, 0xdd,
        0x13, 0xf1, 0xb6, 0x45, 0xd0, 0x67, 0x81, 0xe7, 0x8a, 0x2d, 0x37, 0x77, 0xb3, 0xe6, 0xb6,
        0xcc, 0xe5, 0x95, 0xaa, 0xa1, 0x13, 0xdd, 0x13, 0xef, 0xe3, // parameter body
        0x18, 0x28, 0xbf, 0x32, 0xd4, 0x4c, 0x4f, 0x62, 0xd3, 0xc2, 0xc2, 0xf0, 0x25, 0xa2, 0x3e,
        0x8b, 0x18, 0x7a, 0xc2, 0xf0, 0x25, 0xa2, 0x3e, 0x8b, 0x28, 0xbf, 0x32, 0xd4, 0x4c, 0x4f,
        0x62, 0xd3, 0x0f, 0x18, 0xe4, 0xc8, 0x5c, 0x28, 0xf5, 0xc2, 0x8f, 0xd3, 0x2f, 0x31, 0x80,
        0xdd, 0xc2, 0xd6, 0x74, 0x69, 0xa5, 0x9b, 0xe3, // local system
        8, 0x24, 4, 0x01, 0, 0, // next surface row
        0x18, 0xe4, 0x0f, 0xe4, 0x18, 0xe5, 0x0f, 0x18, 0xe6, 0xe3,
    ];
    let rows = rows(&payload);

    let systems = plane_local_systems_for_rows(&payload, &rows);
    assert_eq!(systems.len(), 1);
    assert_eq!(systems[0].surface_id, 7);
    assert_eq!(
        systems[0].frame().origin,
        Some([-1.335_000_000_000_026_4, 17.5, -3.595_135_602_449_500_5])
    );
    assert_eq!(systems[0].frame().u_axis(), Some([0.0, 0.0, 1.0]));
    assert_eq!(
        systems[0].frame().normal(),
        Some([-0.992_546_151_641_322_1, 0.121_869_343_405_147_49, 0.0])
    );
    assert_eq!(systems[0].body.len(), 52);
}

#[test]
fn compound_bounded_cylinder_local_system_retains_its_terminal_radius() {
    let body = [
        0xe3, // preceding envelope close
        0xc2, 0xc2, 0xf0, 0x25, 0xa2, 0x3e, 0x8e, 0x41, 0xbf, 0x32, 0xd4, 0x4c, 0x4f, 0x62, 0x28,
        0x18, 0x28, 0xbf, 0x32, 0xd4, 0x4c, 0x4f, 0x62, 0x28, 0xc2, 0xc2, 0xf0, 0x25, 0xa2, 0x3e,
        0x8e, 0x18, 0xe5, 0x0f, 0x45, 0x40, 0x15, 0xaa, 0x6c, 0xe9, 0x90, 0x2d, 0x37, 0x64, 0xc9,
        0x7b, 0x47, 0x11, 0xb1, 0x46, 0x30, 0x0d, 0x52, 0x7e, 0x52, 0x15, 0x76, 0x6e, 0x66, 0xd0,
        0x97, 0x1d, 0xc9, 0xe3, 0xe3, // radius and close
        0x82, 0x52, 0x01, // following row-local control payload
    ];

    let frame = decode_compound_local_system_cylinder_frame(&body, &scalar::ScalarCache::default())
        .expect("complete compound-bounded frame");
    assert_eq!(
        frame.frame().origin(),
        [
            -0.000_490_864_005_609_825_7,
            23.393_699_364_519_936,
            -16.052_039_999_999_998
        ]
    );
    assert_eq!(frame.frame().axis(), [0.0, 0.0, -1.0]);
    assert_eq!(
        frame.frame().ref_direction(),
        [-0.992_546_151_641_322_3, 0.121_869_343_405_145_1, 0.0]
    );
    assert_eq!(frame.radius.get(), 0.606_300_635_480_064_5);
    assert_eq!(frame.length, None);
}

#[test]
fn rejects_duplicate_surface_ids() {
    let duplicate_ids = [
        7, 0x22, 4, 0x01, 0, 0, // first id 7
        7, 0x24, 4, 0x01, 0, 0, // second id 7
    ];
    assert!(rows(&duplicate_ids).is_empty());
}

#[test]
fn unique_surface_projection_excludes_every_collided_identity() {
    let row = |id, offset| SurfaceRow {
        id,
        kind: SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset,
    };
    let rows = [row(7, 10), row(8, 20), row(7, 30)];

    assert_eq!(
        crate::identity::uniquely_identified_rows(&rows, |row| row.id)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [8]
    );
}

#[test]
fn surface_array_frame_excludes_following_curve_namespace_bytes() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);

    assert_eq!(
        rows(&payload).iter().map(|row| row.id).collect::<Vec<_>>(),
        [7]
    );
}

#[test]
fn sparse_surface_array_retains_rows_but_not_complete_frame() {
    let mut payload = b"srf_array\0\xf8\x03".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    assert_eq!(
        rows(&payload).iter().map(|row| row.id).collect::<Vec<_>>(),
        [7, 8]
    );
    assert!(counted_row_bounds(&payload).is_empty());
    assert!(complete_surface_array_bounds(&payload).is_empty());
}

#[test]
fn a_surface_array_frame_withholds_more_rows_than_the_slots_it_declares() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[8, 0x24, 5, 0x01, 0, 0]);
    payload.extend_from_slice(b"crv_array\0\xf8\x00");

    // The frame declares one slot and two validated headers fall inside it.
    // More headers than slots is structurally invalid, so the frame holds no
    // row.
    assert!(rows(&payload).is_empty());
    assert!(counted_row_bounds(&payload).is_empty());
    assert!(complete_surface_array_bounds(&payload).is_empty());
}

#[test]
fn overfull_frame_retires_a_row_like_header_inside_prototype_field_data() {
    // A prototype pointer value ends at its compound close but the data before
    // the next named prototype field still belongs to the prototype. A row
    // header with a lone control-byte feat_id inside that data must not
    // overfill the counted frame and discard its real row.
    let payload = b"srf_array\0\xf8\x01srf_prim_ptr(plane)\0\xe3\
        \xe0\x00next_cntr_ptr\0\xf1\xe3\x07\x22\xe1\x01\x06\x00\
        \xe0\x01topol_ref_data\0\x00\
        \x09\x22\x04\x01\x06\x00";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, 9);
    assert_eq!(decoded[0].feature_id, 4);
}

#[test]
fn prototype_close_gap_keeps_a_positional_row_before_the_next_named_header() {
    let payload = b"srf_prim_ptr(torus)\0\xe0\x01radius2\0\x2e\x05\x33\xf1\xf7\x0e\xe3\
        \x07\x26\x04\x01\0\0\xe0\x01geom_type\0\x22";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, 7);
}

#[test]
fn lone_control_byte_feat_id_outside_a_prototype_still_decodes_a_row() {
    let payload = b"srf_array\0\xf8\x01\x07\x22\xe1\x01\x06\x00";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, 7);
    assert_eq!(decoded[0].feature_id, 0xe1);
    assert_eq!(decoded[0].next_surface, 0);
}

#[test]
fn named_prototype_parameter_body_cannot_start_a_surface_row() {
    let payload = b"srf_array\0\xf8\x01srf_prim_ptr(torus)\0\xe3\
        \xe0\x02radius1\0\x07\x26\x04\x01\x00\x00\
        \xe0\x02radius2\0\xe4\xe3";

    assert!(rows(payload).is_empty());
}

#[test]
fn signed_surface_dict_scalar_owns_its_tail() {
    let body = [0x73, 0xe4, 0x2f, 0x43, 0, 0xe3, 0xe0];
    let tokens = {
        scalar_tokens(
            SurfaceKind::TorusOrSphere,
            &body,
            &scalar::ScalarCache::default(),
        )
    };

    assert_eq!(tokens.len(), 1);
    assert_eq!(
        tokens[0].value,
        Some(f64::from_be_bytes([
            0x3f, 0xe8, 0xe4, 0x2f, 0x43, 0, 0xe3, 0xe0
        ]))
    );
    assert_eq!(tokens[0].offset, 0);
    assert_eq!(tokens[0].raw.len(), 7);
    assert_eq!(tokens[0].raw, body);
}

#[test]
fn rejects_rows_without_the_fixed_discriminators() {
    assert!(rows(&[7, 0x22, 4, 0x02, 0, 8]).is_empty());
    assert!(rows(&[7, 0x22, 4, 0x01, 0x20, 8]).is_empty());
}

#[test]
fn decodes_named_prototype_scalars_without_promoting_them_to_instances() {
    let payload = b"srf_prim_ptr\0geom_type\0\x24radius\0\x2a\xf4\0\
                    srf_prim_ptr\0geom_type\0\x25half_angle\0\x74\x21\xfb\x54\x44\x2d\x23";
    assert_eq!(prototype_count(payload), 2);
}

#[test]
fn bounds_last_named_prototype_field_at_compound_close() {
    let payload = b"srf_prim_ptr(torus)\0\xe0\x01radius2\0\x2e\x05\x33\xf1\xf7\x0e\xe3\
                    \x07\x26\x04\x01\0\0";
    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(records[0].parameters.len(), 1);
    let field = &records[0].parameters[0];
    assert_eq!(field.name, "radius2");
    assert_eq!(field.body, [0x2e, 0x05, 0x33, 0xf1, 0xf7, 0x0e]);
    assert_eq!(field.value, SurfaceNamedValue::ScalarSequence(vec![2.65]));
}

#[test]
fn parenthesized_prototype_ends_at_legacy_prototype_record() {
    let payload = b"srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03\
        \x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5\
        \xe0\x00srf_prim_ptr\0geom_type\0\x24\
        \xe0\x02radius\0\x2f\x05\x00";

    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(records[0].family, SurfacePrototypeFamily::Plane);
    assert_eq!(records[0].parameters.len(), 1);
    assert_eq!(records[0].parameters[0].name, "local_sys");
}

#[test]
fn parenthesized_prototype_ends_at_peer_entity_record() {
    let payload = b"srf_prim_ptr(plane)\0\xe0\x02local_sys\0\xf9\x04\x03\
        \x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5\
        \xe0\x00entity_ptr(coord_sys)\0\xe3\
        \xe0\x02radius\0\x2f\x05\x00";

    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(records[0].parameters.len(), 1);
    assert_eq!(records[0].parameters[0].name, "local_sys");
}

#[test]
fn analytic_prototype_does_not_claim_nested_curve_parameters() {
    let payload = b"srf_prim_ptr(torus)\0\
        \xe0\x02local_sys\0\xf9\x04\x03\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5\
        \xe0\x02radius1\0\x18\
        \xe0\x02radius2\0\x2f\x05\x00\
        \xe0\x00curve(b_spline)\0\xe3\
        \xe0\x00c_pnts\0\xf8\x04\xf7\x50\xfb";

    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0]
            .parameters
            .iter()
            .map(|parameter| parameter.name.as_str())
            .collect::<Vec<_>>(),
        ["local_sys", "radius1", "radius2"]
    );
}

#[test]
fn terminal_zero_decodes_in_a_bounded_named_scalar_field() {
    let payload = b"srf_prim_ptr(torus)\0\xe0\x01radius1\0\x18\xe3";
    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(records[0].parameters.len(), 1);
    assert_eq!(
        records[0].parameters[0].value,
        SurfaceNamedValue::ScalarSequence(vec![0.0])
    );
}

#[test]
fn summarizes_parenthesized_analytic_prototypes() {
    let payload =
        b"srf_prim_ptr(torus)\0\xe0\x01radius1\0\x18\xe0\x01radius2\0\x2e\x05\x33\xf1\xf7\x0e\xe3";

    assert_eq!(prototype_count(payload), 1);
}

#[test]
fn distinguishes_spline_and_fillet_surface_families() {
    let payload = b"srf_prim_ptr(splsrf)\0\xe3srf_prim_ptr(fillet_srf)\0\xe3";
    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 2);
    assert_eq!(
        records[0].family,
        SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Splsrf)
    );
    assert_eq!(
        records[1].family,
        SurfacePrototypeFamily::Fillet(crate::surface::FilletLabel::FilletSrf)
    );
    assert_eq!(prototype_count(payload), 2);
}

#[test]
fn retains_named_spline_point_and_tangent_arrays() {
    let payload = b"srf_prim_ptr(splsrf)\0\
        \xe0\x02i_points\0\xf9\x02\x02\xe4\x0f\xe4\x0f\
        \xe0\x02end_u_tangts\0\xf9\x01\x02\x0f\xe4\
        \xe0\x02u_params\0\xf8\x02\x0f\xe4\xe3";
    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0].family,
        SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Splsrf)
    );
    assert_eq!(
        records[0].field("i_points").map(|field| &field.value),
        Some(&SurfaceNamedValue::ScalarArray({
            let mut array = crate::surface::arrays::DimensionedScalars::empty(2, 2)
                .expect("valid scalar array");
            array
                .fill_tokens(vec![
                    (Some(1.0), vec![0xe4]),
                    (Some(0.0), vec![0x0f]),
                    (Some(1.0), vec![0xe4]),
                    (Some(0.0), vec![0x0f]),
                ])
                .expect("matching scalar extent");
            array
        }))
    );
    assert_eq!(
        records[0].field("end_u_tangts").map(|field| &field.value),
        Some(&SurfaceNamedValue::ScalarArray({
            let mut array = crate::surface::arrays::DimensionedScalars::empty(1, 2)
                .expect("valid scalar array");
            array
                .fill_tokens(vec![(Some(0.0), vec![0x0f]), (Some(1.0), vec![0xe4])])
                .expect("matching scalar extent");
            array
        }))
    );
    assert_eq!(
        records[0].field("u_params").map(|field| &field.value),
        Some(&SurfaceNamedValue::CountedScalarArray({
            let mut array =
                crate::surface::arrays::CountedScalars::empty(2).expect("valid scalar array");
            array
                .fill_tokens(vec![(Some(0.0), vec![0x0f]), (Some(1.0), vec![0xe4])])
                .expect("matching scalar extent");
            array
        }))
    );
}

#[test]
fn u_params_decode_as_counted_zero_arrays() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let payload = b"srf_prim_ptr(splsrf)\0\xe0\x02u_params\0\xf8\x04\x0f\x0f\x0f\x0f\xe3";
    let arena = DecodeArena::new();
    let service = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &service)
        .expect("small prototype payload is admitted");
    let records = crate::surface::named_prototype_records(
        &ctx,
        payload,
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("parse the named prototype records");
    let Some(SurfaceNamedValue::CountedScalarArray(array)) =
        records[0].field("u_params").map(|field| &field.value)
    else {
        panic!("u_params must decode as a counted array");
    };
    assert_eq!(array.values(), &[Some(0.0); 4]);
}

#[test]
fn v_params_decode_as_counted_zero_arrays() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let payload = b"srf_prim_ptr(splsrf)\0\xe0\x02v_params\0\xf8\x04\x0f\x0f\x0f\x0f\xe3";
    let arena = DecodeArena::new();
    let service = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &service)
        .expect("small prototype payload is admitted");
    let records = crate::surface::named_prototype_records(
        &ctx,
        payload,
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("parse the named prototype records");
    let Some(SurfaceNamedValue::CountedScalarArray(array)) =
        records[0].field("v_params").map(|field| &field.value)
    else {
        panic!("v_params must decode as a counted array");
    };
    assert_eq!(array.values(), &[Some(0.0); 4]);
}

#[test]
fn params_decode_as_counted_zero_arrays() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let payload = b"srf_prim_ptr(tab_cyl)\0\xe0\x02params\0\xf8\x03\xe6\xe3";
    let arena = DecodeArena::new();
    let service = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &service)
        .expect("small prototype payload is admitted");
    let records = crate::surface::named_prototype_records(
        &ctx,
        payload,
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("parse the named prototype records");
    let Some(SurfaceNamedValue::CountedScalarArray(array)) =
        records[0].field("params").map(|field| &field.value)
    else {
        panic!("params must decode as a counted array");
    };
    assert_eq!(array.values(), &[Some(0.0); 3]);
}

#[test]
fn counted_surface_arrays_decode_both_parameter_arrays() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let payload = b"srf_prim_ptr(splsrf)\0\
        \xe0\x02u_params\0\xf8\x02\x0f\x0f\
        \xe0\x02v_params\0\xf8\x02\x0f\x0f\xe3";
    let arena = DecodeArena::new();
    let service = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(payload, &arena, &service)
        .expect("small prototype payload is admitted");
    let records = crate::surface::named_prototype_records(
        &ctx,
        payload,
        &mut crate::lane_refusal::LaneRefusals::new(),
    )
    .expect("parse the named prototype records");
    for name in ["u_params", "v_params"] {
        let Some(SurfaceNamedValue::CountedScalarArray(array)) =
            records[0].field(name).map(|field| &field.value)
        else {
            panic!("{name} must decode as a counted array");
        };
        assert_eq!(array.values(), &[Some(0.0); 2]);
    }
}

#[test]
fn spline_slots_consume_unresolved_tokens_without_scanning_their_payloads() {
    let body = [0xaa, 0xe4, 1, 2, 3, 4, 5, 0xe4];
    let slots = crate::surface::named_spline_scalar_slots(
        &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
        "tangts",
        &body,
        2,
        &scalar::ScalarCache::default(),
        &mut ScalarBodyRefusal::default(),
    )
    .expect("complete spline body");

    assert_eq!(
        slots,
        [
            (None, vec![0xaa, 0xe4, 1, 2, 3, 4, 5]),
            (Some(1.0), vec![0xe4]),
        ]
    );
}

#[test]
fn interpolation_point_aliases_expand_continuation_and_terminal_zero() {
    let body = [0xe4, 0x0f, 0xe4, 0xf9, 0x00, 0x2f, 0x14, 0x00, 0x18];
    for name in ["i_pnts", "i_points"] {
        let slots = crate::surface::named_spline_scalar_slots(
            &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
            name,
            &body,
            6,
            &scalar::ScalarCache::default(),
            &mut ScalarBodyRefusal::default(),
        )
        .expect("complete spline body");
        assert_eq!(
            slots.iter().map(|slot| slot.0).collect::<Vec<_>>(),
            [
                Some(1.0),
                Some(0.0),
                Some(1.0),
                Some(5.0),
                Some(0.0),
                Some(0.0)
            ]
        );
        assert_eq!(slots[3].1, [0x2f, 0x14, 0x00]);
        assert!(slots[5].1.is_empty());
    }
}

#[test]
fn spline_tangents_use_the_signed_coordinate_dict_lattice() {
    let body = [
        0xce, 1, 2, 3, 4, 5, 6, 0x2d, 1, 2, 3, 4, 5, 6, 7, 0x46, 1, 2, 3, 4, 5, 6, 7,
    ];
    for name in ["end_v_tangts", "end_tangts"] {
        let slots = crate::surface::named_spline_scalar_slots(
            &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
            name,
            &body,
            3,
            &scalar::ScalarCache::default(),
            &mut ScalarBodyRefusal::default(),
        )
        .expect("complete spline body");

        assert_eq!(
            slots[0].0,
            Some(f64::from_be_bytes([0xbf, 0xfb, 1, 2, 3, 4, 5, 6]))
        );
        assert_eq!(slots[0].1, body[..7]);
        assert_eq!(
            slots[1].0,
            Some(f64::from_be_bytes([0xc0, 1, 2, 3, 4, 5, 6, 7]))
        );
        assert_eq!(slots[1].1, body[7..15]);
        assert_eq!(
            slots[2].0,
            Some(f64::from_be_bytes([0x40, 1, 2, 3, 4, 5, 6, 7]))
        );
        assert_eq!(slots[2].1, body[15..]);
    }
}

#[test]
fn tabulated_cylinder_parameters_end_the_tangent_field() {
    let payload = b"srf_prim_ptr(tab_cyl)\0\
        \xe0\x02end_tangts\0\xf9\x02\x03\x0f\xe4\x0f\xe4\x0f\x18\
        \xe0\x02params\0\xf8\x03\x0f\
        \x2d\x00\x00\x00\x00\x00\x00\x00\
        \x2d\x08\x00\x00\x00\x00\x00\x00\xe3";
    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(records.len(), 1);
    assert!(matches!(
        records[0].field("end_tangts").map(|field| &field.value),
        Some(SurfaceNamedValue::ScalarArray(array)) if array.values().len() == 6
    ));
    assert_eq!(
        records[0].field("params").map(|field| &field.value),
        Some(&SurfaceNamedValue::CountedScalarArray({
            let mut array =
                crate::surface::arrays::CountedScalars::empty(3).expect("valid scalar array");
            array
                .fill_tokens(vec![
                    (Some(0.0), vec![0x0f]),
                    (Some(2.0), vec![0x2d, 0, 0, 0, 0, 0, 0, 0]),
                    (Some(3.0), vec![0x2d, 8, 0, 0, 0, 0, 0, 0]),
                ])
                .expect("matching scalar extent");
            array
        }))
    );
}

#[test]
fn tabulated_cylinder_control_point_field_expands_contiguous_ids() {
    let payload = b"srf_prim_ptr(tab_cyl)\0\
        \xe0\x00c_pnts\0\xf8\x04\xf7\x50\xfb";

    let records = named_prototype_records(payload, &mut crate::lane_refusal::LaneRefusals::new());

    assert_eq!(
        records[0].tabulated_cylinder_control_point_ids(),
        Some([80, 81, 82, 83])
    );
}

#[test]
fn counted_parameters_expand_compact_zero_runs() {
    let body = [0xe4, 0xe5, 0x0f, 0xe6];

    assert_eq!(
        counted_parameter_scalar_slots(&body, 7, &scalar::ScalarCache::default()),
        Some(vec![
            (Some(1.0), vec![0xe4]),
            (Some(0.0), vec![0xe5]),
            (Some(0.0), vec![]),
            (Some(0.0), vec![0x0f]),
            (Some(0.0), vec![0xe6]),
            (Some(0.0), vec![]),
            (Some(0.0), vec![]),
        ])
    );
}

#[test]
fn counted_parameter_decodes_one_unit_token() {
    let body = [0xe4];
    assert_eq!(
        counted_parameter_scalar_slots(&body, 1, &scalar::ScalarCache::default()),
        Some(vec![(Some(1.0), vec![0xe4])])
    );
}

#[test]
fn counted_parameter_zero_run_fills_the_following_slot() {
    let body = [0xe5];
    assert_eq!(
        counted_parameter_scalar_slots(&body, 2, &scalar::ScalarCache::default()),
        Some(vec![(Some(0.0), vec![0xe5]), (Some(0.0), vec![])])
    );
}

#[test]
fn counted_parameter_decodes_unit_then_zero_tokens() {
    let body = [0xe4, 0x18];
    assert_eq!(
        counted_parameter_scalar_slots(&body, 2, &scalar::ScalarCache::default()),
        Some(vec![(Some(1.0), vec![0xe4]), (Some(0.0), vec![0x18])])
    );
}

#[test]
fn counted_parameters_use_the_exact_extent_to_select_cache_or_zero() {
    let cache = scalar::ScalarCache::from_section(&[0x46, 0, 0, 0, 0, 0, 0, 0]);

    assert_eq!(
        counted_parameter_scalar_slots(&[0x18, 0x00], 1, &cache),
        Some(vec![(Some(2.0), vec![0x18, 0x00])])
    );
    assert_eq!(
        counted_parameter_scalar_slots(&[0x18, 0, 1, 2, 3, 4, 5, 6], 2, &cache),
        Some(vec![
            (Some(0.0), vec![0x18]),
            (
                Some(f64::from_be_bytes([0x40, 0x75, 1, 2, 3, 4, 5, 6])),
                vec![0, 1, 2, 3, 4, 5, 6],
            ),
        ])
    );
}

#[test]
fn counted_parameters_reject_multiple_complete_tokenizations() {
    let cache = scalar::ScalarCache::from_section(&[0x46, 0, 0, 0, 0, 0, 0, 0]);
    let body = [0x18, 0, 0xe5, 0x29, 0x18, 4, 0x29, 5, 0xe6];

    assert_eq!(counted_parameter_scalar_slots(&body, 5, &cache), None);
}

#[test]
fn counted_parameters_require_exact_zero_run_cardinality() {
    let body = [0xe4, 0xe5, 0x0f, 0xe6];

    assert_eq!(
        counted_parameter_scalar_slots(&body, 6, &scalar::ScalarCache::default()),
        None
    );
    assert_eq!(
        counted_parameter_scalar_slots(&body, 8, &scalar::ScalarCache::default()),
        None
    );
}

#[test]
fn tabulated_cylinder_frame_owns_compound_close_bytes_inside_scalars() {
    let mut body = vec![0x00, 0x0c, 0x9a];
    body.extend_from_slice(&[0x4a, 0x13, 0x21, 0xe3, 0xe3, 0x00, 0x00]);
    body.extend_from_slice(&[0xe4, 0x0f]);
    body.extend_from_slice(&[0x4a, 0x13, 0x1f, 0x1c, 0x0b, 0x00, 0x00]);
    body.extend_from_slice(&[0xe4, 0x0f, 0xf7, 0x23, 0xe3]);

    let (frame, frame_end) =
        decode_tabulated_cylinder_frame(&body, &scalar::ScalarCache::default())
            .expect("complete tabulated-cylinder frame");
    assert_eq!(frame.prefixes(), [0x4a, 0xe4, 0x0f, 0x4a, 0xe4, 0x0f]);
    assert_eq!(frame_end, body.len() - 3);

    assert_eq!(
        crate::decode::with_service_context(|ctx| {
            surface_body_compound_close(
                ctx,
                SurfaceKind::Extrusion(crate::surface::ExtrusionVariant::TabulatedCylinder),
                &body,
                &scalar::ScalarCache::default(),
                &mut Vec::new(),
            )
        })
        .expect("compound-close scan is admitted"),
        Some(body.len() - 1)
    );
}

#[test]
fn short_second_coordinate_takes_ieee_byte_one_from_its_unique_frame_partner() {
    const PARTNER_BYTE_1: u8 = 0xb9;
    const SHARED_TAIL: [u8; 6] = [0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc];
    const SHORT_OPENER_OFFSET: usize = 8;
    let frame_body = [
        &[0x00, 0x0c, 0x9a][..],
        &[0xd2, 0x21, 0x43, 0x65, 0x87, 0xa9, 0xcb],
        &[0x2d, 0x1c, 0x10, 0x20, 0x30, 0x40, 0x50, 0x60],
        &[0xbc, 0x13, 0x57, 0x9b, 0xdf, 0x24, 0x68],
        &[0xd0, 0x31, 0x75, 0xb9, 0xfd, 0x42, 0x86],
        &[0x2d, 0x1d, 0x70, 0x60, 0x50, 0x40, 0x30, 0x20],
        &[0x41, PARTNER_BYTE_1],
        &SHARED_TAIL,
    ]
    .concat();
    let (frame, _) = decode_tabulated_cylinder_frame(&frame_body, &scalar::ScalarCache::default())
        .expect("complete tabulated-cylinder frame");
    let point = [
        &[0x2d, 0x3a, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x4d][..],
        &SHARED_TAIL,
    ]
    .concat();
    let mut paired_bytes = [0x3f, PARTNER_BYTE_1, 0, 0, 0, 0, 0, 0];
    paired_bytes[2..].copy_from_slice(&SHARED_TAIL);
    let paired = f64::from_be_bytes(paired_bytes);

    assert_eq!(
        paired_short_second_coordinate(&point, SHORT_OPENER_OFFSET, &frame),
        Some((paired, point.len()))
    );
    let mut other_tail = point.clone();
    *other_tail.last_mut().expect("tail byte") ^= 1;
    assert_eq!(
        paired_short_second_coordinate(&other_tail, SHORT_OPENER_OFFSET, &frame),
        None
    );
    let mut unpaired_opener = point.clone();
    unpaired_opener[SHORT_OPENER_OFFSET] = 0x4c;
    assert_eq!(
        paired_short_second_coordinate(&unpaired_opener, SHORT_OPENER_OFFSET, &frame),
        None
    );
    let mut values = frame.values().get();
    values[2] = paired;
    let mut prefixes = frame.prefixes();
    prefixes[2] = 0x41;
    let repeated = TabulatedCylinderFrame::new(values, prefixes).expect("finite frame");
    assert_eq!(
        paired_short_second_coordinate(&point, SHORT_OPENER_OFFSET, &repeated),
        None
    );
}

#[test]
fn tabulated_cylinder_zero_sweep_bound_does_not_consume_the_next_slot() {
    let body = [
        0x18, 0xe4, 0x0f, 0x00, 0x0c, 0x9a, 0x46, 0x15, 0x64, 0x7b, 0x0d, 0xc3, 0x21, 0xe2, 0x42,
        0xb9, 0x99, 0x78, 0x6b, 0xf6, 0xdd, 0x26, 0xcc, 0x10, 0x4a, 0x14, 0x70, 0xf7, 0x8b, 0x00,
        0x00, 0x18, 0x7b, 0x59, 0x2f, 0x66, 0xa2, 0x53, 0xc6,
    ];

    let (frame, end) = decode_tabulated_cylinder_frame(&body, &scalar::ScalarCache::default())
        .expect("complete zero-bound frame");

    assert_eq!(frame.prefixes(), [0x46, 0x42, 0x78, 0x4a, 0x18, 0x7b]);
    assert_eq!(frame.values()[4], 0.0);
    assert_eq!(end, body.len());
}

#[test]
fn tabulated_cylinder_frame_rejects_nonfinite_coordinates() {
    let prefixes = [0x18; 6];
    for index in 0..6 {
        for invalid in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let mut values = [0.0; 6];
            values[index] = invalid;
            assert!(TabulatedCylinderFrame::new(values, prefixes).is_none());
        }
    }
    let values = [-1.0, 0.0, 1.0, 2.0, 3.0, 4.0];
    let frame = TabulatedCylinderFrame::new(values, prefixes).unwrap();
    assert_eq!(frame.values(), values);
    assert_eq!(frame.prefixes(), prefixes);
}

/// A bounded scalar body encodes its declared slots sequentially and skips no
/// byte between slot encodings, and the format gives a byte that no scalar
/// encoding defines no width. A body that states such a byte is refused, and
/// the slot it refuses at is the one the byte stands in.
#[test]
fn an_undefined_prefix_in_a_scalar_body_refuses_the_complete_body() {
    let cache = scalar::ScalarCache::default();

    // `0xe4` is one and `0x0f` is zero; `0x00` defines no scalar form.
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f, 0x0f],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        Some(vec![Some(1.0), Some(0.0), Some(0.0)])
    );
    // The same body with the undefined byte at slot 0, slot 1 and slot 2.
    assert_eq!(
        crate::surface::scalar_slots(
            &[0x00, 0x0f, 0x0f],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x00, 0x0f],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f, 0x00],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    // The first two slots decode, so the refusal is at slot 2 and not earlier:
    // a two-slot declaration over the same two prefixes decodes.
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f],
            2,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        Some(vec![Some(1.0), Some(0.0)])
    );
}

/// The field declares exactly its slot count and each declared slot consumes
/// one complete scalar token, so a bounded scalar body that ends before its
/// declared count states a slot it does not encode and is refused. It is not
/// read as trailing absent slots.
#[test]
fn a_scalar_body_shorter_than_its_declared_count_is_refused() {
    let cache = scalar::ScalarCache::default();

    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f],
            2,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        Some(vec![Some(1.0), Some(0.0)])
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[],
            1,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[],
            0,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        Some(Vec::new())
    );
}

/// The format states no rule for a byte left in a bounded scalar body after
/// its last declared slot, so such a body is refused and no rule is invented
/// for the byte.
#[test]
fn a_scalar_body_longer_than_its_declared_count_is_refused() {
    let cache = scalar::ScalarCache::default();

    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f, 0x0f],
            3,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        Some(vec![Some(1.0), Some(0.0), Some(0.0)])
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4, 0x0f, 0x0f],
            2,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
    assert_eq!(
        crate::surface::scalar_slots(
            &[0xe4],
            0,
            &cache,
            &mut super::super::ScalarBodyRefusal::default()
        ),
        None
    );
}

/// A refused bounded scalar body is recorded by name. The note states the
/// record, the field, the declared slot count, and the slot and the byte the
/// refusal stands at, or the length of a body that states fewer slots than it
/// declares. The field bytes survive as an opaque value either way.
#[test]
fn a_refused_scalar_body_names_the_record_the_field_and_the_slot() {
    let cache = scalar::ScalarCache::default();
    let family = SurfacePrototypeFamily::Plane;
    let record = "creo surface prototype plane at offset 96";

    // `f9 01 03` declares three scalar slots. `0xe4` is one and `0x0f` is
    // zero; `0x00` defines no scalar form.
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let undefined = [0xf9, 0x01, 0x03, 0xe4, 0x00, 0x0f];
    assert!(matches!(
        super::named_surface_value(
            &family,
            "data_dbls",
            &undefined,
            &cache,
            &record,
            &mut refusals
        ),
        SurfaceNamedValue::Opaque(bytes) if bytes == undefined
    ));
    assert_eq!(
        refusals.take_records(),
        [format!(
            "{record}: named field `data_dbls` declares 3 scalar slots and states byte 0x00 \
             at slot 1, which no scalar form defines"
        )]
    );

    // The same declaration over a body that encodes two slots.
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let short = [0xf9, 0x01, 0x03, 0xe4, 0x0f];
    assert!(matches!(
        super::named_surface_value(
            &family,
            "data_dbls",
            &short,
            &cache,
            &record,
            &mut refusals
        ),
        SurfaceNamedValue::Opaque(bytes) if bytes == short
    ));
    assert_eq!(
        refusals.take_records(),
        [format!(
            "{record}: named field `data_dbls` declares 3 scalar slots and encodes 2 in 2 bytes"
        )]
    );

    // A two-slot declaration over the same three encoded slots.
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    let long = [0xf9, 0x01, 0x02, 0xe4, 0x0f, 0x0f];
    assert!(matches!(
        super::named_surface_value(
            &family,
            "data_dbls",
            &long,
            &cache,
            &record,
            &mut refusals
        ),
        SurfaceNamedValue::Opaque(bytes) if bytes == long
    ));
    assert_eq!(
        refusals.take_records(),
        [format!(
            "{record}: named field `data_dbls` declares 2 scalar slots and ends them at byte 2 \
             of 3"
        )]
    );

    // A body every declared slot encodes states no refusal.
    let mut refusals = crate::lane_refusal::LaneRefusals::new();
    assert!(matches!(
        super::named_surface_value(
            &family,
            "data_dbls",
            &[0xf9, 0x01, 0x03, 0xe4, 0x0f, 0x0f],
            &cache,
            &record,
            &mut refusals
        ),
        SurfaceNamedValue::ScalarArray(_)
    ));
    assert!(refusals.take_records().is_empty());
}

#[test]
fn prototype_envelopes_use_the_frame_slot_lane_with_angular_literals() {
    let cache = scalar::ScalarCache::default();
    let family = SurfacePrototypeFamily::Cylinder;
    let record = "creo surface prototype cylinder at offset 96";
    let envelope = |body: &[u8]| {
        let mut refusals = crate::lane_refusal::LaneRefusals::new();
        let value =
            super::named_surface_value(&family, "envlp", body, &cache, &record, &mut refusals);
        assert!(refusals.take_records().is_empty(), "{body:02x?}");
        let SurfaceNamedValue::ScalarArray(array) = value else {
            panic!("envelope {body:02x?} decodes as scalars");
        };
        array.values().to_vec()
    };
    let pi = std::f64::consts::PI;

    // `18` zero, `48 2e 00` and `2f 2e 00` lattice values, `11` pi.
    assert_eq!(
        envelope(&[0xf9, 0x02, 0x02, 0x18, 0x48, 0x2e, 0x00, 0x11, 0x2f, 0x2e, 0x00]),
        [Some(0.0), Some(-15.0), Some(pi), Some(15.0)]
    );
    // `00 12 1a` replaces the low byte of pi/2; `01 13 28 a8` the two low
    // bytes of 2*pi.
    let mut half_pi = std::f64::consts::FRAC_PI_2.to_be_bytes();
    half_pi[7] = 0x1a;
    let mut tau = std::f64::consts::TAU.to_be_bytes();
    tau[6..].copy_from_slice(&[0x28, 0xa8]);
    assert_eq!(
        envelope(&[
            0xf9, 0x02, 0x02, 0x00, 0x12, 0x1a, 0x18, 0x01, 0x13, 0x28, 0xa8, 0x2f, 0x2e, 0x00
        ]),
        [
            Some(f64::from_be_bytes(half_pi)),
            Some(0.0),
            Some(f64::from_be_bytes(tau)),
            Some(15.0)
        ]
    );
    // `14` positive 3*pi/2, `15` negative pi, `16` negative pi/2.
    assert_eq!(
        envelope(&[0xf9, 0x02, 0x02, 0x14, 0x15, 0x16, 0x18]),
        [
            Some(3.0 * std::f64::consts::FRAC_PI_2),
            Some(-pi),
            Some(-std::f64::consts::FRAC_PI_2),
            Some(0.0)
        ]
    );
    // `e4` repeats the preceding slot, and `46` is a negative lattice value.
    assert_eq!(
        envelope(&[
            0xf9, 0x02, 0x02, 0x46, 0x2e, 0, 0, 0, 0, 0, 0, 0x48, 0x2e, 0x00, 0x2f, 0x2e, 0x00,
            0xe4
        ]),
        [Some(-15.0), Some(-15.0), Some(15.0), Some(15.0)]
    );
}

/// The bounded spline scalar body obeys the rules of the bounded scalar body
/// it is: a body shorter than its declared count, and a body with a byte left
/// after its last declared slot, are both refused.
#[test]
fn a_spline_scalar_body_that_is_not_exactly_its_declared_slots_is_refused() {
    let cache = scalar::ScalarCache::default();
    let family = SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline);
    // Three complete eight-byte `2d` world coordinates.
    let body = [
        0x2d, 1, 2, 3, 4, 5, 6, 7, 0x2d, 1, 2, 3, 4, 5, 6, 8, 0x2d, 1, 2, 3, 4, 5, 6, 9,
    ];

    assert!(crate::surface::named_spline_scalar_slots(
        &family,
        "tangts",
        &body,
        3,
        &cache,
        &mut ScalarBodyRefusal::default()
    )
    .is_some());
    // The same bytes under a four-slot declaration end one slot early.
    assert_eq!(
        crate::surface::named_spline_scalar_slots(
            &family,
            "tangts",
            &body,
            4,
            &cache,
            &mut ScalarBodyRefusal::default()
        ),
        None
    );
    // The same bytes under a two-slot declaration leave eight bytes over.
    assert_eq!(
        crate::surface::named_spline_scalar_slots(
            &family,
            "tangts",
            &body,
            2,
            &cache,
            &mut ScalarBodyRefusal::default()
        ),
        None
    );
}

#[test]
fn terminal_six_scalar_frame_does_not_select_a_plane_production() {
    let coordinates = [2.0_f64, 3.0, 4.0, 2.0, 5.0, 6.0];
    let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
    for coordinate in coordinates {
        let image = coordinate.to_be_bytes();
        assert_eq!(image[0], 0x40);
        payload.push(0x46);
        payload.extend_from_slice(&image[1..]);
    }
    payload.push(0xe3);
    let record = parameter_records(&payload).remove(0);
    let frame = record
        .terminal_scalar_frame()
        .expect("lexical terminal run");
    assert_eq!(frame.slots.len(), coordinates.len());
    assert_eq!(
        frame
            .slots
            .iter()
            .map(|slot| slot.value)
            .collect::<Vec<_>>(),
        coordinates.map(Some)
    );
    let row = SurfaceRow {
        id: record.surface_id,
        kind: SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: crate::surface::BoundaryType::Code00,
        next_surface: 0,
        offset: 0,
    };
    assert!(crate::surface::positional_frame_planes(&[record], &[row]).is_empty());
}

#[test]
fn terminal_scalar_frame_keeps_gaps_and_opaque_end_distinct() {
    let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
    payload.extend_from_slice(&[0xe4, 0xe4, 0xe4, 0x5f, 0xe4, 0xe4, 0xe4]);
    payload.push(0xe3);
    let record = parameter_records(&payload).remove(0);
    assert_eq!(
        record
            .scalar_frames
            .iter()
            .map(|frame| frame.slots.len())
            .collect::<Vec<_>>(),
        [3, 3]
    );
    assert_eq!(
        record
            .terminal_scalar_frame()
            .expect("last contiguous run")
            .slots
            .len(),
        3
    );
    let mut with_opaque_end = record;
    with_opaque_end.body.push(0x5f);
    assert!(with_opaque_end.terminal_scalar_frame().is_none());
}

#[test]
fn compact_reading_keeps_a_frame_the_packed_reading_overfills() {
    // c5 10 20 is a packed feat_id that makes a second header in a one-slot frame.
    let payload = b"srf_array\0\xf8\x01\x07\x22\x04\x01\x00\x00\x05\x22\xc5\x10\x20\x01\x00\x00";
    let ids = rows(payload).iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(ids, vec![7]);
    assert!(crate::surface::rows_with_packed_readings(payload)
        .1
        .is_empty());
}

#[test]
fn packed_reading_over_a_compact_row_is_reported() {
    // feat_id c5 01 00 gives next 00; feat_id c5 gives next 01.
    let payload = b"srf_array\0\xf8\x01\x05\x22\xc5\x01\x00\x01\x00\x00";
    let (decoded, readings) = crate::surface::rows_with_packed_readings(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(
        (decoded[0].feature_id, decoded[0].next_surface),
        (0x5_0100, 0)
    );
    assert_eq!(
        readings,
        vec![crate::surface::PackedRowReading {
            frame_start: Some(b"srf_array\0\xf8\x01".len()),
            kept: crate::surface::KeptRowReading::Packed,
            replaced: 1,
        }]
    );
    assert_eq!(
        positional_body_start(payload, &decoded[0]),
        Some(b"srf_array\0\xf8\x01".len() + 8)
    );
}

#[test]
fn named_packed_field_stops_at_a_frame_label() {
    let payload = b"srf_array\0\xf8\x01\
        \xe0\x01geom_id\0\x05\xe0\x01geom_type\0\x22\
        \xe0\x01feat_id\0\x04\xe0\x01orient\0\x01\
        \xe0\x01boundary_type\0\x00\xe0\x01next_geom_ptr\0\xc0\x4ecrv_array\0";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].next_surface, 0xc0);
}

#[test]
fn named_packed_field_stops_at_a_named_record_header() {
    let payload = b"srf_array\0\xf8\x01\
        \xe0\x01geom_id\0\xc5\xe0\x01geom_type\0\x22\
        \xe0\x01feat_id\0\x04\xe0\x01orient\0\x01\
        \xe0\x01boundary_type\0\x00\xe0\x01next_geom_ptr\0\x00";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].id, 0xc5);
}

#[test]
fn packed_reading_that_loses_rows_to_duplicate_ids_keeps_the_compact_rows() {
    // The packed feat_id c5 10 20 makes a second id 5, and both ids 5 drop.
    let payload = b"srf_array\0\xf8\x01\x05\x22\x04\x01\x00\x00\x05\x22\xc5\x10\x20\x01\x00\x00";
    let (decoded, readings) = crate::surface::rows_with_packed_readings(payload);
    assert_eq!(
        decoded
            .iter()
            .map(|row| (row.id, row.feature_id))
            .collect::<Vec<_>>(),
        vec![(5, 4)]
    );
    assert!(readings.is_empty());
}

#[test]
fn one_overfilled_frame_keeps_the_compact_reading_of_every_frame() {
    let payload = b"srf_array\0\xf8\x01\
        \xc0\x4e\x05\x22\x04\x01\x00\x00\x07\x22\xc5\x10\x20\x01\x00\x00\
        srf_array\0\xf8\x01\x05\x22\xc5\x10\x20\x01\x00\x00";
    let (decoded, readings) = crate::surface::rows_with_packed_readings(payload);
    assert_eq!(
        decoded
            .iter()
            .map(|row| (row.id, row.offset))
            .collect::<Vec<_>>(),
        vec![(5, 14)]
    );
    // The second frame's packed feat_id row is the passed-over packed reading.
    assert_eq!(
        readings,
        vec![crate::surface::PackedRowReading {
            frame_start: Some(40),
            kept: crate::surface::KeptRowReading::Compact,
            replaced: 1,
        }]
    );
}

#[test]
fn cross_section_rows_and_frame_completeness_share_one_reading() {
    // The packed reading forms two boundary-01 rows; the compact one forms one
    // boundary-00 row, which the cross-section filter keeps.
    let payload = b"srf_array\0\xf8\x02\
        \x05\x22\xc5\x01\x00\x01\x01\x00\
        \xe3\xc0\x4e\x85\x22\x04\x01\x01\x00";
    let (decoded, readings) = crate::surface::cross_section_rows_with_packed_readings(payload);
    assert_eq!(
        decoded.iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![5]
    );
    assert!(readings.is_empty());
    assert_eq!(
        rows(payload).iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![5]
    );
    assert!(complete_surface_array_bounds(payload).is_empty());
}

#[test]
fn cross_section_filter_keeps_the_unframed_compact_row() {
    let payload = b"Sld_Xsections\0\x05\x22\x04\x01\x00\x00\
        srf_array\0\xf8\x01\x07\x22\xc5\x01\x01\x01\x00\x00";
    assert_eq!(
        cross_section_rows(payload)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        vec![5]
    );
}

#[test]
fn cross_section_filter_keeps_a_frame_the_packed_reading_overfills() {
    let payload = b"srf_array\0\xf8\x01\
        \x05\x22\x04\x01\x00\x00\x07\x22\xc5\x01\x01\x01\x00\x00";
    assert_eq!(
        cross_section_rows(payload)
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        vec![5]
    );
}

#[test]
fn packed_reading_outside_counted_frames_is_reported() {
    let payload = b"\x05\x22\xc5\x01\x00\x01\x00\x00";
    let (decoded, readings) = crate::surface::rows_with_packed_readings(payload);
    assert_eq!(
        decoded
            .iter()
            .map(|row| (row.feature_id, row.next_surface))
            .collect::<Vec<_>>(),
        vec![(0x5_0100, 0)]
    );
    assert_eq!(
        readings,
        vec![crate::surface::PackedRowReading {
            frame_start: None,
            kept: crate::surface::KeptRowReading::Packed,
            replaced: 1,
        }]
    );
}

#[test]
fn packed_reading_that_frames_a_row_keeps_the_unframed_compact_rows() {
    let payload = b"\x05\x22\x04\x01\x00\x00srf_array\0\xf8\x01\xc0\x4e\x85\x22\x04\x01\x00\x00";
    let (decoded, readings) = crate::surface::rows_with_packed_readings(payload);
    assert_eq!(
        decoded.iter().map(|row| row.id).collect::<Vec<_>>(),
        vec![5]
    );
    assert_eq!(
        readings,
        vec![crate::surface::PackedRowReading {
            frame_start: Some(18),
            kept: crate::surface::KeptRowReading::Compact,
            replaced: 1,
        }]
    );
}

#[test]
fn packed_id_outside_every_frame_is_no_row() {
    let payload = b"\xe3\xc0\x4e\x85\x22\x04\x01\x00\x00";
    assert!(rows(payload).is_empty());
}

#[test]
fn packed_next_pointer_does_not_cross_a_row_close() {
    // c5 e3 07 would join row A's next pointer to row B's id.
    let payload = b"srf_array\0\xf8\x02\
        \x05\x22\x04\x01\x00\xc5\xe3\
        \x07\x22\x04\x01\x00\x00\xe4\xe3";
    let decoded = rows(payload);
    assert_eq!(
        decoded
            .iter()
            .map(|row| (row.id, row.next_surface))
            .collect::<Vec<_>>(),
        vec![(5, 0xc5), (7, 0)]
    );
    assert_eq!(
        positional_body_start(payload, &decoded[0]),
        Some(b"srf_array\0\xf8\x02".len() + 6)
    );
}

#[test]
fn packed_next_pointer_does_not_cross_a_named_record_header() {
    let payload = b"srf_array\0\xf8\x01\x05\x22\x04\x01\x00\xc5\xe0\x01envlp\0";
    let decoded = rows(payload);
    assert_eq!(decoded.len(), 1);
    assert_eq!(decoded[0].next_surface, 0xc5);
}

#[test]
fn spline_parameters_read_the_banded_positive_dict_heads() {
    for (prefix, value) in [(0x54, 0.18), (0x58, 0.22)] {
        let bytes = f64::to_be_bytes(value);
        let mut body = vec![prefix];
        body.extend_from_slice(&bytes[2..]);
        let slots = crate::surface::named_spline_scalar_slots(
            &SurfacePrototypeFamily::Spline(crate::surface::SplineLabel::Spline),
            "u_params",
            &body,
            1,
            &scalar::ScalarCache::default(),
            &mut ScalarBodyRefusal::default(),
        )
        .expect("complete spline parameter body");
        assert_eq!(slots, [(Some(value), body)]);
    }
}

#[test]
fn forward_find_answers_each_query_as_find_from_does() {
    let haystack = b"..crv_array\0..crv_array\0crv_array\0..";
    let needle = b"crv_array\0";
    let mut forward = crate::surface::ForwardFind::new(haystack, needle);
    for from in [0, 0, 3, 2, 14, 15, 24, 25, 1, 36, 37, 100, 13] {
        assert_eq!(
            forward.at_or_after(from),
            cadmpeg_core::bytes::find_from(haystack, needle, from),
            "query at {from}"
        );
    }
}
