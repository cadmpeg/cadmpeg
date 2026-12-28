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
        0xaa => vec![lead, flag, 0x32, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0],
        0xb7 => vec![lead, flag, 0x5e, 0, 7, 0, 0, 0, 1, 0],
        _ => vec![lead, flag, 0x5e, 0, 7, 0, 0, 0],
    };
    let ids = |bytes: &[u8]| {
        object_stream_frames(bytes)
            .map(|frame| frame.object_id)
            .collect::<Vec<_>>()
    };
    for (lead, flag) in [
        (0xa8, 0x03),
        (0xa8, 0x13),
        (0xa8, 0x83),
        (0xa8, 0x93),
        (0xaa, 0x0b),
        (0xaa, 0x1b),
        (0xaa, 0x8b),
        (0xb5, 0x03),
        (0xb5, 0x13),
        (0xb5, 0x83),
        (0xb5, 0x93),
        (0xb7, 0x0b),
        (0xb7, 0x1b),
        (0xb7, 0x8b),
    ] {
        let one = frame(lead, flag);
        assert_eq!(ids(&one), [7]);
        assert_eq!(object_stream_run_ranges(&one), vec![0..one.len()]);
        let after_a_frame = [frame(0xb5, 0x03), one.clone()].concat();
        assert_eq!(ids(&after_a_frame), [7, 7]);
        let after_other_bytes = [vec![0xff], one].concat();
        assert_eq!(ids(&after_other_bytes), [7]);
    }
    assert!(ids(&frame(0xb5, 0x23)).is_empty());
}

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

#[test]
fn object_frame_decodes_width_four_suffixed_ab_headers() {
    for (lead, flag, family) in [
        (0xb7, 0x0b, 0xb5),
        (0xb7, 0x1b, 0xb5),
        (0xb7, 0x8b, 0xb5),
        (0xaa, 0x0b, 0xa8),
        (0xaa, 0x1b, 0xa8),
        (0xaa, 0x8b, 0xa8),
    ] {
        let bytes = if lead == 0xaa {
            vec![lead, flag, 0x32, 0, 0, 0, 0, 7, 0, 0, 0, 1, 0]
        } else {
            vec![lead, flag, 0x5e, 0, 7, 0, 0, 0, 1, 0]
        };
        let frame = ObjectFrame::at(&bytes, 0).expect("suffixed width-4 header");
        assert_eq!(
            (frame.family, frame.object_id, frame.end),
            (family, 7, bytes.len())
        );
    }
}
