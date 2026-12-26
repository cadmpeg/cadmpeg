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
            normal: cadmpeg_ir::units::UnitVector3::X_AXIS,
            u_axis: cadmpeg_ir::units::UnitVector3::Y_AXIS,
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
