// SPDX-License-Identifier: Apache-2.0
use super::{named, positional, Refusal};
use crate::surface::fillet::{read_scalars_with, ScalarLane};

fn scalars(values: &[f64]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| std::iter::once(0xed).chain(value.to_be_bytes()))
        .collect()
}

fn envelope() -> [f64; 10] {
    [-2.0, -3.0, 2.0, 3.0, -2.0, -3.0, 5.0, 2.0, 3.0, 5.0]
}

fn frame(z: f64) -> [f64; 12] {
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, z]
}

fn positional_body(envelope: &[f64; 10], frame: &[f64; 12]) -> Vec<u8> {
    let mut bytes = scalars(envelope);
    bytes.extend([0xf7, 7, 0xe3]);
    bytes.extend(scalars(frame));
    bytes.extend([0xe1, 0xf7, 8, 0xe3]);
    bytes
}

fn named_body(envelope: &[f64; 10], frame: &[f64; 12]) -> Vec<u8> {
    let mut bytes = scalars(&envelope[..4]);
    bytes.extend(b"\xe0\x02outline\0\xf9\x02\x03");
    bytes.extend(scalars(&envelope[4..]));
    bytes.extend(b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    bytes.extend(scalars(frame));
    bytes.extend(b"\xe0\x00frst_cntr_ptr\0");
    bytes
}

#[test]
fn complete_positional_and_named_planes_keep_the_stored_chart() {
    for (env, matrix) in [
        (envelope(), frame(5.0)),
        (
            [0.0, 0.0, 1.0, 1.0, 3.0, 4.0, 5.0, 3.0, 4.0, 5.0],
            frame(5.0),
        ),
    ] {
        for reading in [
            positional(&positional_body(&env, &matrix)),
            named(&named_body(&env, &matrix), 0),
        ] {
            let (outline, frame) = reading.expect("complete stored plane");
            assert_eq!(outline, env);
            assert_eq!(frame.origin(), [0.0, 0.0, 5.0]);
            assert_eq!(frame.axis(), [0.0, 0.0, 1.0]);
            assert_eq!(frame.ref_direction(), [1.0, 0.0, 0.0]);
        }
    }
}

#[test]
fn frame_outline_disagreement_is_refused_for_both_layouts() {
    for z in [-5.0, 4.0] {
        assert_eq!(
            positional(&positional_body(&envelope(), &frame(z))),
            Err(Refusal::FrameOutline)
        );
        assert_eq!(
            named(&named_body(&envelope(), &frame(z)), 0),
            Err(Refusal::FrameOutline)
        );
    }
    let mut point = envelope();
    point[7..].copy_from_slice(&[-2.0, -3.0, 5.0]);
    assert_eq!(
        positional(&positional_body(&point, &frame(4.0))),
        Err(Refusal::FrameOutline)
    );
}

#[test]
fn parameter_rectangle_must_reproduce_the_outline_box() {
    let mut env = envelope();
    env[0] = -1.0;
    assert_eq!(
        positional(&positional_body(&env, &frame(5.0))),
        Err(Refusal::FrameOutline)
    );
    assert_eq!(
        named(&named_body(&env, &frame(5.0)), 0),
        Err(Refusal::FrameOutline)
    );
}

#[test]
fn incomplete_or_nonrigid_frames_and_unbounded_runs_are_refused() {
    let body = positional_body(&envelope(), &frame(5.0));
    for end in 0..body.len() {
        assert!(matches!(
            positional(&body[..end]),
            Err(Refusal::Envelope | Refusal::Frame)
        ));
    }
    let body = named_body(&envelope(), &frame(5.0));
    for end in 0..body.len() {
        assert!(matches!(
            named(&body[..end], 0),
            Err(Refusal::Envelope | Refusal::Frame)
        ));
    }
    let mut matrix = frame(5.0);
    matrix[4] = -1.0;
    assert_eq!(
        positional(&positional_body(&envelope(), &matrix)),
        Err(Refusal::Frame)
    );
    assert_eq!(
        named(&named_body(&envelope(), &matrix), 0),
        Err(Refusal::Frame)
    );
    assert_eq!(positional(&[0x18, 0xe7, 11]), Err(Refusal::Envelope));
}

#[test]
fn tilted_plane_requires_the_same_box_as_its_parameter_image() {
    let h = std::f64::consts::FRAC_1_SQRT_2;
    let matrix = [h, 0.0, h, 0.0, 1.0, 0.0, -h, 0.0, h, 0.0, 0.0, 0.0];
    let env = [-1.0, -1.0, 1.0, 1.0, -h, -1.0, -h, h, 1.0, h];
    let body = positional_body(&env, &matrix);
    let (_, frame) = positional(&body).expect("tilted box image");
    assert_eq!(frame.origin(), [0.0; 3]);
    let mut wrong = env;
    wrong[9] += 0.5;
    assert_eq!(
        positional(&positional_body(&wrong, &matrix)),
        Err(Refusal::FrameOutline)
    );
}

#[test]
fn surface_stream_side_is_in_the_grouped_scalar_lead() {
    for (lead, expected) in [(0x2d, 16.5), (0x46, -16.5)] {
        let raw = 16.5_f64.to_be_bytes();
        let mut bytes = scalars(&[-2.0, -3.0, 2.0, 3.0, -2.0]);
        bytes.extend(std::iter::once(lead).chain(raw.into_iter().skip(1)));
        bytes.extend(scalars(&[-3.0, 2.0]));
        bytes.extend(std::iter::once(lead).chain(raw.into_iter().skip(1)));
        bytes.extend(scalars(&[3.0]));
        bytes.push(0xe3);
        bytes.extend(scalars(&[
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0, expected, 0.0,
        ]));
        bytes.extend([0xe1, 0xe3]);
        let (env, frame) = positional(&bytes).expect("signed outline and frame agree");
        assert_eq!(env[5], expected);
        assert_eq!(env[8], expected);
        assert_eq!(frame.origin(), [0.0, expected, 0.0]);
        bytes.truncate(8);
        assert_eq!(positional(&bytes), Err(Refusal::Envelope));
    }
}

#[test]
fn named_default_plane_reads_zero_one_and_the_complete_dict_coordinates() {
    let negative_half = [0x45, 0xe0, 0, 0, 0, 0, 0];
    let positive = [0x5c, 0, 0, 0, 0, 0, 0];
    let mut bytes = negative_half.to_vec();
    bytes.push(0x18);
    bytes.extend(positive);
    bytes.push(0x0f);
    bytes.extend(b"\xe0\x02outline\0\xf9\x02\x03");
    bytes.push(0x18);
    bytes.extend(negative_half);
    bytes.extend([0x18, 0x18]);
    bytes.extend(positive);
    bytes.push(0x0f);
    bytes.extend(b"\xe0\x00srf_prim_ptr(plane)\0\xe3\xe0\x02local_sys\0\xf9\x04\x03");
    bytes.extend([
        0x18, 0x18, 0x0f, 0x0f, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18,
    ]);
    bytes.extend(b"\xe0\x00frst_cntr_ptr\0");
    let (env, frame) = named(&bytes, 0).expect("complete named stream");
    assert_eq!(
        env,
        [-0.5, 0.0, 0.265_625, 1.0, 0.0, -0.5, 0.0, 0.0, 0.265_625, 1.0]
    );
    assert_eq!(frame.axis(), [1.0, 0.0, 0.0]);
    assert_eq!(named(&bytes[..5], 0), Err(Refusal::Envelope));
}

#[test]
fn complete_definition_frames_must_state_the_same_plane() {
    let (_, stored) = positional(&positional_body(&envelope(), &frame(5.0))).expect("stored frame");
    let mut definition = frame(5.0);
    assert!(super::definition_agrees(stored, definition));
    definition[11] = -5.0;
    assert!(!super::definition_agrees(stored, definition));
    definition = [1.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 5.0];
    assert!(!super::definition_agrees(stored, definition));
}

#[test]
fn compound_frame_close_is_bounded_and_cannot_complete_a_short_matrix() {
    let mut bytes = scalars(&envelope());
    bytes.extend([0xf7, 0x0c, 0xe3]);
    bytes.extend(scalars(&frame(5.0)));
    assert_eq!(positional(&bytes), Err(Refusal::Frame));
    bytes.push(0xe3);
    let (_, stored) = positional(&bytes).expect("complete frame with a compound close");
    assert_eq!(stored.origin(), [0.0, 0.0, 5.0]);
    let mut incomplete = scalars(&envelope());
    incomplete.extend([0xf7, 0x0c, 0xe3]);
    incomplete.extend(scalars(&frame(5.0)[..11]));
    incomplete.push(0xe3);
    assert_eq!(positional(&incomplete), Err(Refusal::Frame));
}

#[test]
fn surface_constant_replacements_and_four_byte_images_keep_all_stored_bits() {
    let (values, end) = read_scalars_with(
        &[
            0x00, 0x0c, 0xf0, 0x01, 0x0c, 0x95, 0xf0, 0xeb, 0x40, 0x59, 0, 0,
        ],
        0,
        3,
        ScalarLane::SurfaceRow,
    )
    .expect("complete scalar tokens");
    assert_eq!(end, 12);
    assert_eq!(
        values
            .iter()
            .map(|value| value.to_bits())
            .collect::<Vec<_>>(),
        [
            0x3fb9_9999_9999_99f0,
            0x3fb9_9999_9999_95f0,
            100.0_f64.to_bits(),
        ]
    );
    for short in [
        &[0x00, 0x0c][..],
        &[0x01, 0x0c, 0x95][..],
        &[0xeb, 0x40, 0x59, 0][..],
    ] {
        assert_eq!(positional(short), Err(Refusal::Envelope));
    }
}

#[test]
fn tilted_active_datum_plane_is_retained_without_frame_outline_loss() {
    let angle = 0.6_f64;
    let (sine, cosine) = angle.sin_cos();
    let u_axis = [cosine, 0.0, sine];
    let v_axis = [0.0, 1.0, 0.0];
    let normal = [-sine, 0.0, cosine];
    let origin = [-1.0, 0.0, 2.0];
    let [u0, v0, u1, v1] = [-2.0, -3.0, 4.0, 5.0];
    let corners = [[u0, v0], [u0, v1], [u1, v0], [u1, v1]].map(|[a, b]| {
        std::array::from_fn::<_, 3, _>(|i| origin[i] + a * u_axis[i] + b * v_axis[i])
    });
    let lo = std::array::from_fn::<_, 3, _>(|i| {
        corners.iter().map(|p| p[i]).fold(f64::INFINITY, f64::min)
    });
    let hi = std::array::from_fn::<_, 3, _>(|i| {
        corners
            .iter()
            .map(|p| p[i])
            .fold(f64::NEG_INFINITY, f64::max)
    });
    let env = [u0, v0, u1, v1, lo[0], lo[1], lo[2], hi[0], hi[1], hi[2]];
    let mat = [
        u_axis[0], v_axis[0], normal[0], u_axis[1], v_axis[1], normal[1], u_axis[2], v_axis[2],
        normal[2], origin[0], origin[1], origin[2],
    ];
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x22, 4, 0x01, 0x01, 0]);
    payload.extend(scalars(&env));
    payload.push(0xe3);
    payload.extend(scalars(&mat));
    payload.extend([0xe1, 0xe3]);
    let mut losses = Vec::new();
    let planes = crate::datum::planes_and_frames(&payload, &mut losses);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(planes.len(), 1);
    match &planes[0] {
        crate::datum::ActiveDatumPlane::Tilted(stored) => {
            assert_eq!(stored.row.id, 7);
            assert_eq!(stored.frame.origin(), origin);
            assert_eq!(stored.frame.axis(), normal);
            assert_eq!(stored.frame.ref_direction(), u_axis);
        }
        crate::datum::ActiveDatumPlane::AxisAligned(_) => {
            panic!("expected tilted active datum plane")
        }
    }
    assert!(crate::datum::planes(&payload, &mut Vec::new()).is_empty());

    // A tilted active datum plane whose outline disagrees with its frame still fails.
    let mut bad_payload = b"srf_array\0\xf8\x01".to_vec();
    bad_payload.extend_from_slice(&[8, 0x22, 4, 0x01, 0x01, 0]);
    let mut bad_env = env;
    bad_env[9] += 1.0;
    bad_payload.extend(scalars(&bad_env));
    bad_payload.push(0xe3);
    bad_payload.extend(scalars(&mat));
    bad_payload.extend([0xe1, 0xe3]);
    let mut bad_losses = Vec::new();
    assert!(crate::datum::planes_and_frames(&bad_payload, &mut bad_losses).is_empty());
    assert_eq!(bad_losses.len(), 1);
    assert_eq!(
        bad_losses[0].code,
        crate::loss::CreoLossCode::ConstructionPlaneUnread.kind()
    );
}
