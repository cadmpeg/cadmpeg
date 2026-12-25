// SPDX-License-Identifier: Apache-2.0
use super::{insert_frame, object_stream_frames, object_stream_run_ranges, ObjectFrame};
use crate::test_support::test_b5::append_b5_record;

#[test]
fn object_stream_frame_walk_descends_only_into_a8_b5_children() {
    let b5 = |class: u8, object_id: u32, payload: &[u8]| {
        let mut frame = vec![
            0xb5,
            0x03,
            class,
            u8::try_from(payload.len()).expect("fixture value fits u8"),
        ];
        frame.extend_from_slice(&object_id.to_le_bytes());
        frame.extend_from_slice(payload);
        frame
    };
    let nested_b5 = b5(0x5e, 7, &[0x00]);
    let mut wrapper = vec![0xa8, 0x03, 0x34];
    wrapper.extend_from_slice(
        &u32::try_from(nested_b5.len())
            .expect("small wrapper payload")
            .to_le_bytes(),
    );
    wrapper.extend_from_slice(&8u32.to_le_bytes());
    wrapper.extend_from_slice(&nested_b5);

    let mut nested_a8 = vec![0xa8, 0x03, 0x21];
    nested_a8.extend_from_slice(&1u32.to_le_bytes());
    nested_a8.extend_from_slice(&10u32.to_le_bytes());
    nested_a8.push(0x00);
    let peer_b5 = b5(0x5e, 9, &nested_a8);
    wrapper.extend_from_slice(&peer_b5);

    let frames = object_stream_frames(&wrapper).collect::<Vec<_>>();
    assert_eq!(
        frames
            .iter()
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 8), (0xb5, 0x5e, 7), (0xb5, 0x5e, 9)]
    );
}

#[test]
fn object_stream_frame_walk_ignores_marker_shaped_a8_payload_bytes() {
    let mut nested_b5 = vec![0xb5, 0x03, 0x5e, 0x01];
    nested_b5.extend_from_slice(&7u32.to_le_bytes());
    nested_b5.push(0x00);

    let mut payload = vec![0x00; 4];
    payload.extend_from_slice(&nested_b5);
    let mut wrapper = vec![0xa8, 0x03, 0x34];
    wrapper.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("small wrapper payload")
            .to_le_bytes(),
    );
    wrapper.extend_from_slice(&8u32.to_le_bytes());
    wrapper.extend_from_slice(&payload);

    assert_eq!(
        object_stream_frames(&wrapper)
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 8)]
    );
}

#[test]
fn object_stream_frame_walk_requires_a_length_closed_a8_child_run() {
    let mut nested_b5 = vec![0xb5, 0x03, 0x5e, 0x01];
    nested_b5.extend_from_slice(&7u32.to_le_bytes());
    nested_b5.push(0x00);
    let mut wrapper = vec![0xa8, 0x03, 0x34];
    let payload_len = nested_b5.len() + 1;
    wrapper.extend_from_slice(
        &u32::try_from(payload_len)
            .expect("small wrapper payload")
            .to_le_bytes(),
    );
    wrapper.extend_from_slice(&8u32.to_le_bytes());
    wrapper.extend_from_slice(&nested_b5);
    wrapper.push(0x00);

    assert_eq!(
        object_stream_frames(&wrapper)
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 8)]
    );
}

#[test]
fn object_stream_frame_walk_ignores_marker_shaped_inline_surface_poles() {
    let mut bytes = crate::test_support::test_a5a8::a8_surface_stream();
    let mut nested_b5 = vec![0xb5, 0x03, 0x5e, 0x01];
    nested_b5.extend_from_slice(&7u32.to_le_bytes());
    nested_b5.push(0x00);
    bytes[11 + 100..11 + 100 + nested_b5.len()].copy_from_slice(&nested_b5);

    assert_eq!(
        object_stream_frames(&bytes)
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 0xdeca_fbad)]
    );
}

#[test]
fn object_stream_frame_walk_descends_after_inline_surface_poles() {
    let mut bytes = crate::test_support::test_a5a8::a8_surface_stream();
    let mut nested_b5 = vec![0xb5, 0x03, 0x5e, 0x01];
    nested_b5.extend_from_slice(&7u32.to_le_bytes());
    nested_b5.push(0x00);
    bytes.extend_from_slice(&nested_b5);
    let payload_len = u32::try_from(bytes.len() - 11).expect("small surface payload");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());

    assert_eq!(
        object_stream_frames(&bytes)
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 0xdeca_fbad), (0xb5, 0x5e, 7)]
    );
}

#[test]
fn object_stream_frame_walk_descends_after_inline_surface_tail() {
    let mut bytes = crate::test_support::test_a5a8::a8_inline_tail_surface_stream();
    let mut nested_b5 = vec![0xb5, 0x03, 0x5e, 0x01];
    nested_b5.extend_from_slice(&7u32.to_le_bytes());
    nested_b5.push(0x00);
    bytes.extend_from_slice(&nested_b5);
    let payload_len = u32::try_from(bytes.len() - 11).expect("small surface payload");
    bytes[3..7].copy_from_slice(&payload_len.to_le_bytes());

    assert_eq!(
        object_stream_frames(&bytes)
            .map(|frame| (frame.family, frame.class, frame.object_id))
            .collect::<Vec<_>>(),
        vec![(0xa8, 0x34, 0xdeca_fbad), (0xb5, 0x5e, 7)]
    );
}

#[test]
fn object_stream_runs_end_at_non_frame_bytes() {
    let frame = |object_id: u32| {
        let mut bytes = vec![0xb5, 0x03, 0x5e, 0x01];
        bytes.extend_from_slice(&object_id.to_le_bytes());
        bytes.push(0x00);
        bytes
    };
    let first = frame(7);
    let second = frame(9);
    let mut bytes = first.clone();
    bytes.push(0xff);
    bytes.extend_from_slice(&second);

    assert_eq!(
        object_stream_run_ranges(&bytes),
        vec![0..first.len(), first.len() + 1..bytes.len()]
    );
}

#[test]
fn object_stream_runs_cross_complete_vertex_allocations() {
    let mut bytes = crate::test_support::test_b5::b5_closed_triangle_stream();
    append_b5_record(&mut bytes, 0x5e, 900, &[]);

    assert_eq!(object_stream_run_ranges(&bytes), vec![0..bytes.len()]);
}

#[test]
fn object_stream_runs_include_complete_inline_surface_frames() {
    let bytes = crate::test_support::test_b5::a8_inline_surface_stream_with_native_vertex_chain();

    assert_eq!(object_stream_run_ranges(&bytes), vec![0..bytes.len()]);
}

#[test]
fn a_frame_with_a_two_byte_word_stays_in_its_run() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 1, &[]);
    bytes.extend([0xb7, 0x0b, 0x5e, 2]);
    bytes.extend(300_u32.to_le_bytes());
    bytes.extend([0x01, 0x00, 0x85, 0x86]);
    append_b5_record(&mut bytes, 0x5f, 500, &[]);
    let frames = object_stream_frames(&bytes).collect::<Vec<_>>();
    assert_eq!(
        frames
            .iter()
            .map(|frame| {
                let ObjectFrame {
                    start,
                    end,
                    family,
                    class,
                    object_id,
                    ..
                } = *frame;
                (start, end, family, class, object_id)
            })
            .collect::<Vec<_>>(),
        [
            (0, 8, 0xb5, 0x27, 1),
            (8, 20, 0xb5, 0x5e, 300),
            (20, 28, 0xb5, 0x5f, 500)
        ]
    );
    assert_eq!(frames[1].payload(&bytes), Some(&[0x85, 0x86][..]));
}

#[test]
fn every_flag_starts_a_frame_where_a_frame_can_start() {
    let frame = |lead: u8, flag: u8| match lead {
        0xa8 => vec![lead, flag, 0x32, 0, 0, 0, 0, 7, 0, 0, 0],
        0xb7 => vec![lead, flag, 0x5e, 0, 7, 0, 0, 0, 1, 0],
        _ => vec![lead, flag, 0x5e, 0, 7, 0, 0, 0],
    };
    let ids = |bytes: &[u8]| {
        object_stream_frames(bytes)
            .map(|frame| frame.object_id)
            .collect::<Vec<_>>()
    };
    for (lead, flag, stands_alone) in [
        (0xa8, 0x03, true),
        (0xa8, 0x13, true),
        (0xa8, 0x83, true),
        (0xa8, 0x93, false),
        (0xb5, 0x03, true),
        (0xb5, 0x13, true),
        (0xb5, 0x83, true),
        (0xb5, 0x93, false),
        (0xb7, 0x0b, false),
    ] {
        let one = frame(lead, flag);
        assert_eq!(ids(&one), [7]);
        assert_eq!(object_stream_run_ranges(&one), vec![0..one.len()]);
        let after_a_frame = [frame(0xb5, 0x03), one.clone()].concat();
        assert_eq!(ids(&after_a_frame), [7, 7]);
        let after_other_bytes = [vec![0xff], one].concat();
        assert_eq!(ids(&after_other_bytes).len(), usize::from(stands_alone));
    }
    assert!(ids(&frame(0xb5, 0x23)).is_empty());
}

/// The two header forms of a B5 record differ in a word before the payload.
#[test]
fn an_identity_names_one_record_in_any_header_form() {
    let mut plain = Vec::new();
    append_b5_record(&mut plain, 0x5d, 7, &[1, 2]);
    let mut other = Vec::new();
    append_b5_record(&mut other, 0x5d, 7, &[1, 3]);
    let word = [0xb7, 0x0b, 0x5d, 2, 7, 0, 0, 0, 9, 9, 1, 2];
    let held = |copies: &[&[u8]]| {
        let bytes = copies.concat();
        let mut frames = std::collections::HashMap::new();
        for frame in object_stream_frames(&bytes) {
            insert_frame(&mut frames, &bytes, frame);
        }
        frames[&7].map(|frame: ObjectFrame| frame.start)
    };
    assert_eq!(held(&[&plain, &word]), Some(0));
    assert_eq!(held(&[&plain, &other]), None);
    assert_eq!(held(&[&plain, &other, &plain]), None);
}
