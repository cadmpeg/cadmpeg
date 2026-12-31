// SPDX-License-Identifier: Apache-2.0

use super::*;

const IDENTITY: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
const RECTANGLE: [f64; 10] = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0];

fn literal(value: f64) -> Vec<u8> {
    match value {
        0.0 => vec![0x18],
        1.0 => vec![0x0f],
        -1.0 => vec![0x10],
        _ => {
            let image = value.to_be_bytes();
            let head = match image.first() {
                Some(0x3f) => 0x28,
                Some(0x40) => 0x2d,
                Some(0xbf) => 0x41,
                Some(0xc0) => 0x46,
                _ => panic!("test literal outside selected exponent groups"),
            };
            [vec![head], image.get(1..).expect("IEEE tail").to_vec()].concat()
        }
    }
}

fn literals(values: &[f64]) -> Vec<u8> {
    values.iter().flat_map(|value| literal(*value)).collect()
}

fn body(envelope: &[u8], frame: &[u8]) -> Vec<u8> {
    [envelope, &[0xe3], frame, &[0xe3]].concat()
}

#[test]
fn complete_row_requires_rectangle_box_and_right_handed_rotation_agreement() {
    let frame = literals(&IDENTITY);
    let bytes = body(&literals(&RECTANGLE), &frame);
    let plane = read_body(&bytes).expect("complete rectangle");
    assert_eq!(plane.envelope, RECTANGLE);
    assert_eq!(plane.frame.get(), IDENTITY);
    assert!(!plane.point_box);
    let mut mismatched = RECTANGLE;
    *mismatched.get_mut(9).expect("last corner") = 1.0;
    assert_eq!(read_body(&body(&literals(&mismatched), &frame)), None);
    let mut left_handed = IDENTITY;
    *left_handed.get_mut(8).expect("normal Z") = -1.0;
    assert_eq!(
        read_body(&body(&literals(&RECTANGLE), &literals(&left_handed))),
        None
    );
}

#[test]
fn lattice_widths_read_signed_ieee_images_and_refuse_truncated_slots() {
    let cases: &[(&[u8], f64)] = &[
        (
            &[0x1c, 0xd0, 0x00, 0x00],
            f64::from_bits(0x3cd0_0000_0000_0000),
        ),
        (
            &[0x23, 0x10, 0, 0, 0, 0, 0, 0],
            f64::from_bits(0x3e10_0000_0000_0000),
        ),
        (
            &[0x3c, 0x10, 0, 0, 0, 0, 0, 0],
            -f64::from_bits(0x3e10_0000_0000_0000),
        ),
        (&[0x29, 0xe0, 0xaa], f64::from_bits(0x3fe0_aaaa_aaaa_aaaa)),
        (&[0x2a, 0xe0, 0xaa], f64::from_bits(0x3fe0_aa00_0000_0000)),
        (
            &[0x2b, 0xe0, 0xaa, 0xbb],
            f64::from_bits(0x3fe0_aabb_0000_0000),
        ),
        (
            &[0x2c, 0xe0, 0, 0, 0, 0, 1],
            f64::from_bits(0x3fe0_0000_0000_0100),
        ),
        (&[0x41, 0xe0, 0, 0, 0, 0, 0, 0], -0.5),
    ];
    for (token, expected) in cases {
        let envelope = [*token, &literals(&[0.0; 9])].concat();
        let bytes = body(&envelope, &literals(&IDENTITY));
        let plane = read_body(&bytes).expect("point box with finite scalar");
        assert_eq!(plane.envelope.first(), Some(expected));
        let truncated = token
            .get(..token.len().checked_sub(1).expect("token length"))
            .expect("short token");
        assert_eq!(read_body(truncated), None);
    }
}

#[test]
fn signed_dict_tokens_and_constants_keep_their_stored_values() {
    let envelope = [
        &[0x0e, 0x0d, 0x04, 0x10][..],
        &[0x71, 0, 0, 0, 0, 0, 0],
        &[0xb9, 0, 0, 0, 0, 0, 0],
        &[0x18],
        &[0x71, 0, 0, 0, 0, 0, 0],
        &[0xb9, 0, 0, 0, 0, 0, 0],
        &[0x18],
    ]
    .concat();
    let bytes = body(&envelope, &literals(&IDENTITY));
    let plane = read_body(&bytes).expect("signed point box");
    assert_eq!(
        plane.envelope,
        [
            0.5,
            0.25,
            f64::from_bits(0x3fef_ffff_ffff_ffff),
            -1.0,
            0.6875,
            -0.6875,
            0.0,
            0.6875,
            -0.6875,
            0.0
        ]
    );
    assert_eq!(read_body(&body(&[0xa4; 10], &literals(&IDENTITY))), None);
}

#[test]
fn constant_replacement_reads_one_tenth_selector() {
    let tenth = f64::from_bits(0x3fb9_9999_9999_999a);
    let mut envelope = literals(&[0.0, 0.0, 1.0]);
    envelope.extend([0x00, 0x0c, 0x9a]);
    envelope.extend(literals(&[0.0, 0.0, 0.0, 1.0, tenth, 0.0]));
    let bytes = body(&envelope, &literals(&IDENTITY));
    let plane = read_body(&bytes).expect("tenth upper bound");
    assert_eq!(plane.envelope[3], tenth);
    let mut truncated = literals(&[0.0, 0.0, 1.0]);
    truncated.extend([0x00, 0x0c]);
    assert_eq!(read_body(&body(&truncated, &literals(&IDENTITY))), None);
}

#[test]
fn fixed_and_counted_repeats_stay_inside_each_owned_field() {
    for (repeat, count) in [
        (&[0xe4][..], 1usize),
        (&[0xe5], 2),
        (&[0xe6], 3),
        (&[0xe7, 9], 9),
    ] {
        let suffix = 9usize.checked_sub(count).expect("bounded repeat");
        let envelope = [&[0x18][..], repeat, &vec![0x18; suffix]].concat();
        let bytes = body(&envelope, &literals(&IDENTITY));
        let plane = read_body(&bytes).expect("bounded repeat");
        assert_eq!(plane.envelope, [0.0; 10]);
    }
    for invalid in [&[0xe7, 10][..], &[0xe7, 0], &[0xe7, 0x80, 9], &[0xe7, 0xf1]] {
        assert_eq!(
            read_body(&body(
                &[&[0x18][..], invalid].concat(),
                &literals(&IDENTITY)
            )),
            None
        );
    }
    assert_eq!(read_body(&body(&[0xe4; 10], &literals(&IDENTITY))), None);
    let envelope = literals(&RECTANGLE);
    let frame = [
        literals(&IDENTITY).get(..11).expect("eleven literals"),
        &[0xe6],
    ]
    .concat();
    assert_eq!(read_body(&body(&envelope, &frame)), None);
}

#[test]
fn envelope_reference_and_frame_linkage_end_at_their_own_boundaries() {
    let envelope = literals(&RECTANGLE);
    let frame = literals(&IDENTITY);
    for reference in [&[][..], &[0xf7, 0x1d], &[0xf7, 0x81, 0x23]] {
        for close in [
            &[0xe3][..],
            &[0xe1, 0xe3],
            &[0xe1, 0xe1, 0xe3],
            &[0xe1, 0xe1, 0xe0],
            &[0xe1, 0xf7, 0x1f, 0xe3],
        ] {
            let bytes = [envelope.as_slice(), reference, &[0xe3], &frame, close].concat();
            let plane = read_body(&bytes).expect("bounded linkage");
            let suffix = close
                .get(..close.len().checked_sub(1).expect("closing byte"))
                .expect("frame linkage");
            assert_eq!(plane.frame_body, [frame.as_slice(), suffix].concat());
            assert_eq!(
                plane.envelope_body.len(),
                envelope
                    .len()
                    .checked_add(reference.len())
                    .expect("envelope extent")
            );
        }
    }
    for invalid in [&[0xf7, 0][..], &[0xf7, 0x80, 0x1d], &[0xf7, 0xe3]] {
        assert_eq!(
            read_body(&body(&[envelope.as_slice(), invalid].concat(), &frame)),
            None
        );
        assert_eq!(
            read_body(
                &[
                    envelope.as_slice(),
                    &[0xe3],
                    &frame,
                    &[0xe1],
                    invalid,
                    &[0xe3]
                ]
                .concat()
            ),
            None
        );
    }
}

#[test]
fn first_positional_instance_owns_the_named_frame_wrapper() {
    let envelope = literals(&RECTANGLE);
    let frame = literals(&IDENTITY);
    let bytes = [
        envelope.as_slice(),
        NAMED_FRAME,
        &frame,
        &[0xf1, 0xf7, 0x19, 0xe3],
    ]
    .concat();
    let plane = read_body(&bytes).expect("first positional instance");
    assert!(!plane.compound_closed);
    let wrong = [
        envelope.as_slice(),
        NAMED_FRAME,
        &frame,
        &[0xe1, 0xf7, 0x19, 0xe3],
    ]
    .concat();
    assert_eq!(read_body(&wrong), None);
}

#[test]
fn point_box_uses_the_frame_origin_only_on_its_boundary_types() {
    let envelope = literals(&[0.0; 10]);
    let mut translated = IDENTITY;
    *translated.get_mut(11).expect("origin Z") = 8.0;
    let bytes = body(&envelope, &literals(&translated));
    let mut row = SurfaceRow {
        id: 7,
        kind: super::super::SurfaceKind::Plane,
        feature_id: 4,
        reversed: false,
        boundary_type: BoundaryType::Code06,
        next_surface: 0,
        offset: 0,
    };
    for boundary in [BoundaryType::Code06, BoundaryType::CodeF6] {
        row.boundary_type = boundary;
        let plane = read_row(&bytes, &row, 0, bytes.len()).expect("point box boundary");
        assert_eq!(plane.frame.get(), translated);
        assert!(plane.point_box);
    }
    row.boundary_type = BoundaryType::Code00;
    assert_eq!(read_row(&bytes, &row, 0, bytes.len()), None);
}

#[test]
fn complete_row_callers_keep_point_box_coordinates_and_frame_origin_separate() {
    let envelope = literals(&[0.0; 10]);
    let mut translated = IDENTITY;
    *translated.get_mut(11).expect("origin Z") = 8.0;
    let bytes = body(&envelope, &literals(&translated));
    let plane = read_body(&bytes).expect("point box row");
    let row = super::super::SurfaceRow {
        boundary_type: BoundaryType::Code06,
        ..crate::test_support::surface_row(7, super::super::SurfaceKind::Plane, 4, 0)
    };
    let system =
        super::super::complete_row_local_system(&row, 0, &plane).expect("complete row system");
    assert_eq!(system.frame().origin, Some([0.0, 0.0, 8.0]));
    assert_eq!(system.frame().normal(), Some([0.0, 0.0, 1.0]));
    assert_eq!(
        system.classification,
        super::super::LocalSystemClassification::StoredRow
    );
    let mut envelope = super::super::complete_row_envelope(&row, 0, &plane);
    let before = envelope.clone();
    super::super::reconcile_plane_envelope_literals(
        std::slice::from_mut(&mut envelope),
        std::slice::from_ref(&system),
        &scalar::ScalarCache::default(),
        &mut Vec::new(),
    );
    assert_eq!(envelope, before);
    assert_eq!(
        super::super::frame_bound_outline_planes(&[envelope], &[system]).next(),
        None
    );
}

#[test]
fn scalar_payload_control_bytes_do_not_end_the_envelope() {
    let value = f64::from_bits(0x4000_e300_e002_0000);
    let envelope = [literal(value), literals(&[0.0; 9])].concat();
    let bytes = body(&envelope, &literals(&IDENTITY));
    let plane = read_body(&bytes).expect("control bytes inside IEEE payload");
    assert_eq!(plane.envelope.first(), Some(&value));
    assert_eq!(plane.envelope_body, envelope);
    let close = cadmpeg_core::decode::test_support::with_decode_context(
        &bytes,
        &cadmpeg_core::decode::DecodePolicy::service(),
        |ctx| {
            super::super::surface_row_compound_close(
                ctx,
                &crate::test_support::surface_row(7, super::super::SurfaceKind::Plane, 4, 0),
                &bytes,
                &scalar::ScalarCache::default(),
                &mut Vec::new(),
            )
        },
    )
    .expect("bounded envelope");
    assert_eq!(close, Some(envelope.len()));
    assert_eq!(read_body(&[0x2d, 0xe3]), None);
}

#[test]
fn stated_signs_place_a_tilted_plane_with_a_symmetric_rectangle() {
    let half = 3.0_f64.sqrt() / 2.0;
    let envelope = literals(&[
        -1.0,
        0.0,
        1.0,
        2.0,
        3.5,
        0.0,
        3.0 - half,
        4.5,
        2.0,
        3.0 + half,
    ]);
    let payload = half.to_be_bytes();
    let (_, tail) = payload.split_at(2);
    let positive = [&[0x76][..], tail].concat();
    let negative = [&[0xbe][..], tail].concat();
    let minus_half = [0x43, 0xe0, 0x00];
    let frame = [
        minus_half.as_slice(),
        &[0x18],
        &positive,
        &[0x18, 0x0f, 0x18],
        &negative,
        &[0x18],
        &minus_half,
        &literals(&[4.0, 0.0, 3.0]),
    ]
    .concat();
    let bytes = body(&envelope, &frame);
    let plane = read_body(&bytes).expect("tilted plane row");
    let row = crate::test_support::surface_row(7, super::super::SurfaceKind::Plane, 4, 0);
    let system =
        super::super::complete_row_local_system(&row, 0, &plane).expect("complete row system");
    assert_eq!(system.frame().origin, Some([4.0, 0.0, 3.0]));
    let normal = system.frame().normal().expect("stored normal");
    for (value, expected) in normal.into_iter().zip([half, 0.0, -0.5]) {
        assert!((value - expected).abs() < 1.0e-9);
    }
}

#[test]
fn withheld_and_refused_rows_keep_the_older_envelope_reading() {
    let envelopes = |bytes: &[u8], row: &super::super::SurfaceRow, complete_rows| {
        let mut losses = Vec::new();
        let records = cadmpeg_core::decode::test_support::with_decode_context(
            bytes,
            &cadmpeg_core::decode::DecodePolicy::service(),
            |ctx| {
                super::super::plane_envelopes_for_rows_cached(
                    ctx,
                    &scalar::ScalarCache::default(),
                    bytes,
                    std::slice::from_ref(row),
                    &mut losses,
                    |_| true,
                    complete_rows,
                )
            },
        )
        .expect("bounded envelopes");
        (records.len(), losses.len())
    };
    // `f7 1d` is a canonical reference that only the complete row grammar reads.
    let linked = [literals(&RECTANGLE).as_slice(), &[0xf7, 0x1d]].concat();
    let bytes = [
        vec![7, 0x22, 4, 0x01, 0, 0],
        body(&linked, &literals(&IDENTITY)),
    ]
    .concat();
    let row = crate::test_support::surface_row(7, super::super::SurfaceKind::Plane, 4, 0);
    assert_eq!(envelopes(&bytes, &row, true), (1, 0));
    assert_eq!(envelopes(&bytes, &row, false), (0, 1));
    let row_body = body(&linked, &literals(&IDENTITY));
    let close = cadmpeg_core::decode::test_support::with_decode_context(
        &row_body,
        &cadmpeg_core::decode::DecodePolicy::service(),
        |ctx| {
            super::super::plane_envelope_compound_close(
                ctx,
                &row_body,
                &scalar::ScalarCache::default(),
                &mut Vec::new(),
            )
        },
    )
    .expect("bounded search");
    assert_eq!(close, None);
}
