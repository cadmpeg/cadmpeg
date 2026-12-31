// SPDX-License-Identifier: Apache-2.0

use cadmpeg_test_support::bytes::push_fields;

mod scalar_slots;

use crate::surface::admitted_counted_parameter_body;
use crate::surface::outline_planes;
use crate::surface::plane_frame;
use crate::surface::OutlinePlane;
use crate::surface::PlaneEnvelope;
use crate::surface::PlaneEnvelopeRecord;

fn envelope_record(
    envelope: PlaneEnvelope,
    corner_coordinate_equal: [Option<bool>; 3],
) -> PlaneEnvelopeRecord {
    PlaneEnvelopeRecord {
        surface_id: 42,
        body: Vec::new(),
        envelope,
        corner_coordinate_equal,
        scalar_tokens: Vec::new(),
        row_offset: 10,
        offset: 20,
    }
}

#[test]
fn derives_one_held_coordinate_outline_plane() {
    let records = [envelope_record(
        PlaneEnvelope::Standard {
            bounds_2d: [[Some(0.0), Some(1.0)], [Some(0.0), Some(1.0)]],
            corners_3d: [
                [Some(3.0), Some(-2.0), Some(4.0)],
                [Some(3.0), Some(5.0), Some(9.0)],
            ],
        },
        [Some(true), Some(false), Some(false)],
    )];
    assert_eq!(
        outline_planes(&records),
        vec![OutlinePlane {
            surface_id: 42,
            origin: [3.0, 0.0, 0.0],
            normal: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            u_axis: cadmpeg_ir::scalar::UnitVector3::Y_AXIS,
            offset: 20,
        }]
    );
}

#[test]
fn positional_plane_frame_requires_one_unique_orthogonal_support_pair() {
    let options = |slots: [f64; 12]| slots.map(Some);
    assert_eq!(
        plane_frame(&options([
            1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
        ]))
        .normal(),
        Some([0.0, 0.0, 1.0])
    );
    let first_rank_zero = plane_frame(&options([
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -3.0, 0.0,
    ]));
    assert_eq!(first_rank_zero.origin, Some([0.0, -3.0, 0.0]));
    assert_eq!(first_rank_zero.u_axis(), Some([1.0, 0.0, 0.0]));
    assert_eq!(first_rank_zero.normal(), Some([0.0, -1.0, 0.0]));
    assert_eq!(
        plane_frame(&options([
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
        ]))
        .normal(),
        Some([0.0, 0.0, 1.0])
    );
    assert!(plane_frame(&options([
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
    ]))
    .normal
    .is_none());
    assert!(plane_frame(&options([
        1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ]))
    .normal
    .is_none());
}

#[test]
fn positional_plane_frame_keeps_large_orthogonal_support_normal_unit() {
    let slots = [
        1.0e100, 0.0, 0.0, 0.0, 1.0e100, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];
    let frame = plane_frame(&slots.map(Some));

    assert_eq!(frame.u_axis(), Some([1.0, 0.0, 0.0]));
    assert_eq!(frame.normal(), Some([0.0, 0.0, 1.0]));
}

#[test]
fn positional_plane_frame_refuses_overflowed_cross_component() {
    let a = f64::from_bits(0x5fed_817d_bb14_96d1);
    let b = f64::from_bits(0x5fd8_c57e_64a4_a42f);
    let slots = [a, b, 0.0, -b, a, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let frame = plane_frame(&slots.map(Some));

    assert_eq!(frame.origin, Some([0.0, 0.0, 0.0]));
    assert!(frame.u_axis.is_none());
    assert!(frame.normal.is_none());
}

#[test]
fn a_counted_parameter_body_whose_values_start_past_the_body_is_refused() {
    let body = [0xf8u8, 0x03, 0xe6];

    assert_eq!(
        admitted_counted_parameter_body(&body, body.len() + 1, 0),
        None
    );
    assert_eq!(admitted_counted_parameter_body(&body, usize::MAX, 0), None);

    assert_eq!(
        admitted_counted_parameter_body(&body, body.len() - 1, 3),
        Some(&body[body.len() - 1..])
    );
    assert_eq!(
        admitted_counted_parameter_body(&body, body.len() - 1, 4),
        None
    );
}

fn quarter_turn_symmetric_row() -> (Vec<u8>, Vec<u8>) {
    let mut envelope = Vec::new();
    push_fields(&mut envelope, "10 10 0f 0f 10 10 18 0f 0f 18");
    let mut frame = Vec::new();
    for zeros in [3_usize, 3] {
        frame.push(0x41);
        frame.extend_from_slice(&1.0_f64.to_be_bytes()[1..]);
        frame.extend(std::iter::repeat_n(0x18, zeros));
    }
    frame.extend_from_slice(&[0x0f, 0x18, 0x18, 0x18]);
    (envelope, frame)
}

#[test]
fn a_complete_plane_row_states_a_rotation_its_envelope_cannot_tell_apart() {
    let (envelope, frame) = quarter_turn_symmetric_row();
    let payload = [
        &[7, 0x22, 4, 0x01, 0, 0][..],
        &envelope,
        &[0xe3],
        &frame,
        &[0xe3],
    ]
    .concat();

    let mut losses = Vec::new();
    let systems = super::with_decode_ctx(&payload, |ctx| {
        crate::surface::plane_local_systems(ctx, &payload, &mut losses)
    });

    assert_eq!(systems.len(), 1);
    assert_eq!(systems[0].frame().normal(), Some([0.0, 0.0, 1.0]));
    assert_eq!(systems[0].frame().u_axis(), Some([-1.0, 0.0, 0.0]));
    assert_eq!(systems[0].frame().origin, Some([0.0, 0.0, 0.0]));
    assert!(losses.is_empty());
}

#[test]
fn an_incomplete_plane_row_withholds_a_symmetric_ambiguous_rotation() {
    let (envelope, frame) = quarter_turn_symmetric_row();
    let mut losses = Vec::new();
    let reading = crate::surface::plane_frame_by_envelope(
        None,
        &envelope,
        &frame,
        (7, 0),
        &crate::scalar::ScalarCache::default(),
        &mut losses,
    );

    assert!(reading.is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::CreoLossCode::PlaneAngularFrameUnresolved.kind()
    );
    assert!(losses[0]
        .message
        .contains("multiple angular rotation sign assignments reproduce the envelope extrema"));
}

#[test]
fn a_plane_row_with_a_positional_and_a_named_extent_has_one_envelope() {
    let mut payload = vec![7, 0x22, 4, 0x01, 0, 0];
    push_fields(&mut payload, "18 18 0f 0f 18 18 18 0f 0f 18 e3");
    payload.extend_from_slice(b"\xe0\x02outline\0\xf9\x02\x03");
    push_fields(&mut payload, "18 18 18 0f 0f 18");

    let envelopes = super::with_decode_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_with_losses(ctx, &payload, &mut Vec::new())
    });

    assert_eq!(envelopes.len(), 1);
    assert!(matches!(
        envelopes[0].envelope,
        PlaneEnvelope::Standard {
            bounds_2d: [[Some(_), Some(_)], [Some(_), Some(_)]],
            ..
        }
    ));
}

#[test]
fn an_oblique_frame_admits_corners_within_the_envelope_tolerance() {
    let (sine, cosine) = (0.6, 0.8);
    let frame = plane_frame(
        &[
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, cosine, sine, 0.0, 0.0, 0.0,
        ]
        .map(Some),
    );
    let record = |difference: f64| {
        let v = frame
            .normal()
            .map(|normal| crate::vecmath::cross(normal, frame.u_axis().expect("chart axis")))
            .expect("oblique frame");
        envelope_record(
            PlaneEnvelope::Standard {
                bounds_2d: [[Some(0.0), Some(0.0)], [Some(1.0), Some(1.0)]],
                corners_3d: [
                    [Some(0.0), Some(v[1].min(0.0)), Some(v[2].min(0.0))],
                    [
                        Some(1.0 + difference),
                        Some(v[1].max(0.0)),
                        Some(v[2].max(0.0)),
                    ],
                ],
            },
            [Some(false); 3],
        )
    };

    assert!(crate::surface::envelope_bounds_match_frame(
        &record(5.0e-10),
        &frame
    ));
    assert!(!crate::surface::envelope_bounds_match_frame(
        &record(1.0e-8),
        &frame
    ));
}

#[test]
fn plane_envelopes_record_loss_for_damaged_named_outline() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"\xe0\x02outline\0\xf9\x02\x03");
    // Only 2 of 6 required scalar slots, then EOF.
    payload.extend_from_slice(&[0x18, 0x18]);

    let parsed_rows = crate::surface::rows(&payload);
    assert_eq!(parsed_rows.len(), 1);
    let mut losses = Vec::new();
    let envelopes = super::with_decode_ctx(&payload, |ctx| {
        crate::surface::plane_envelopes_for_rows(ctx, &payload, &parsed_rows, &mut losses, |_| true)
    });
    assert!(envelopes.is_empty());
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind()),
        "damaged named outline must record PlaneEnvelopeUnresolved"
    );
}

#[test]
fn decode_reports_a_plane_envelope_that_no_reading_reconciles_with_its_frame() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0, 0]);
    let envelope = [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 2.0, 1.0, 1.0, 2.0];
    let frame = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 4.0];
    for fields in [envelope.as_slice(), frame.as_slice()] {
        for value in fields {
            crate::test_support::push_generated_scalar(&mut payload, *value);
        }
        payload.push(0xe3);
    }
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = crate::test_support::decode_section("ND:0:VisibGeom:0", payload);
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::CreoLossCode::PlaneEnvelopeUnresolved.kind()
            && loss.message.contains("Plane 7 ")
    }));
}

#[test]
fn a_plane_frame_ends_before_a_linkage_of_one_or_two_reference_bytes() {
    use crate::surface::{plane_local_system_reading, PlaneLocalSystemReading};
    let rotation = [
        0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x2f, 0x00, 0x00, 0x2f, 0x10, 0x00, 0x2f, 0x20,
        0x00,
    ];
    let read = |linkage: &[u8]| {
        let body = [&rotation[..], linkage].concat();
        super::with_decode_ctx(&body, |ctx| {
            plane_local_system_reading(
                ctx,
                &body,
                &crate::scalar::ScalarCache::default(),
                &mut Vec::new(),
            )
        })
    };
    let plain = read(&[]);
    assert!(matches!(plain, PlaneLocalSystemReading::Frame(..)));
    for linkage in [&[0xe1, 0xf7, 5][..], &[0xe1, 0xf7, 0x85, 0x01]] {
        assert_eq!(read(linkage), plain, "{linkage:x?}");
    }
    for other in [&[0xe1, 0xf7, 0][..], &[0xe1, 0xf7, 5, 5], &[0xe1, 0xf7]] {
        assert_ne!(read(other), plain, "{other:x?}");
    }
}

#[test]
fn a_face_with_a_matrix_column_frame_holds_no_positional_plane() {
    let slot = |offset: usize, value: f64| crate::surface::SurfaceParameterScalar {
        value: Some(value),
        raw: vec![0].into(),
        offset,
    };
    let slots = [-2.0, 8.0, -3.0, 2.0, 8.0, 3.0]
        .into_iter()
        .enumerate()
        .map(|(offset, value)| slot(offset, value))
        .collect();
    let record = crate::surface::SurfaceParameterRecord {
        surface_id: 18,
        body: vec![0, 0, 0, 0, 0, 0, 0xf7, 0x1f],
        scalar_tokens: Vec::new(),
        opaque_spans: Vec::new(),
        scalar_frames: vec![crate::surface::SurfaceParameterScalarFrame { offset: 0, slots }],
        carrier: crate::surface::SurfaceParameterCarrier::Unresolved(
            crate::surface::SurfaceKind::Plane,
        ),
        type26_minor_radius: crate::surface::InlineType26MinorRadius::Absent,
        boundary: crate::surface::SurfaceBodyBoundary::CompoundClose,
        offset: 0,
        body_offset: 0,
    };
    let rows = [crate::test_support::surface_row(
        18,
        crate::surface::SurfaceKind::Plane,
        1,
        0,
    )];
    assert_eq!(
        crate::surface::positional_frame_planes(std::slice::from_ref(&record), &rows, &[]).len(),
        1
    );
    let (sine, cosine) = (0.6, 0.8);
    let mut frame = crate::surface::PlaneLocalSystem {
        surface_id: 18,
        body: Vec::new(),
        slots: [
            cosine, 0.0, sine, 0.0, 1.0, 0.0, -sine, 0.0, cosine, 3.0, 4.0, 8.0,
        ]
        .map(Some),
        layout: Some(crate::scalar::PlaneSupportFrameLayout::RotationColumns),
        classification: crate::surface::LocalSystemClassification::Unclassified,
        row_offset: 0,
        offset: 0,
    };
    assert!(crate::surface::positional_frame_planes(
        std::slice::from_ref(&record),
        &rows,
        std::slice::from_ref(&frame)
    )
    .is_empty());
    frame.surface_id = 19;
    assert_eq!(
        crate::surface::positional_frame_planes(&[record], &rows, &[frame]).len(),
        1
    );
}
