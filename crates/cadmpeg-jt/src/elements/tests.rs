// SPDX-License-Identifier: Apache-2.0
//! Unit tests for JT element framing, partition empty-box sentinels, and
//! raw high-degree topology mask vectors.

use super::{
    decode_raw_u32_vec, frame_raw_u32_vec, jt9_topology_packet_frames,
    parse_jt9_partition_node_body, JtPartitionBounds, JtPartitionBox,
};
use crate::packets::ArithmeticWorkBound;

fn build_partition_body(flags: u32, name: &str, box1: [f32; 6], box2: [f32; 6]) -> Vec<u8> {
    let mut body = Vec::new();
    // Base node: version=1, flags=0, attr_count=0
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    // Group data: version=1, child_count=1, child_id=1
    body.extend_from_slice(&1_u16.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    // Partition tail
    body.extend_from_slice(&flags.to_le_bytes());
    let units: Vec<u16> = name.encode_utf16().collect();
    body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        body.extend_from_slice(&unit.to_le_bytes());
    }
    for value in box1 {
        body.extend_from_slice(&value.to_le_bytes());
    }
    if flags & 1 == 0 {
        for value in box2 {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
    // area = 0.0 and three empty [0, 0] count ranges
    body.extend_from_slice(&0.0_f32.to_le_bytes());
    body.extend_from_slice(&[0_u8; 24]);
    if flags & 1 != 0 {
        for value in box2 {
            body.extend_from_slice(&value.to_le_bytes());
        }
    }
    body
}

#[test]
fn partition_box_accepts_ordered_bounds_and_exact_empty_sentinels() {
    for ordered in [
        [[0.0_f32, -1.0, 2.0], [3.0, 4.0, 5.0]],
        [[-f32::MAX; 3], [f32::MAX; 3]],
        [[3.4e38_f32; 3], [3.4e38_f32; 3]],
    ] {
        let parsed = JtPartitionBox::try_from(ordered).expect("ordered bounds");
        assert_eq!(parsed.get(), ordered);
        assert!(parsed.bounds().is_some());
    }

    for sentinel in [f32::MAX, 3.4e38_f32] {
        let empty = [[sentinel; 3], [-sentinel; 3]];
        let parsed = JtPartitionBox::try_from(empty).expect("empty sentinel");
        assert!(parsed.bounds().is_none());
        let roundtripped = parsed.get();
        for (&lo, &hi) in roundtripped[0].iter().zip(&roundtripped[1]) {
            assert_eq!(lo.to_bits(), sentinel.to_bits());
            assert_eq!(hi.to_bits(), (-sentinel).to_bits());
        }
    }
}

#[test]
fn partition_box_rejects_arbitrary_inverted_and_malformed_bounds() {
    for invalid in [
        [[1.0_f32, 0.0, 0.0], [0.0, 1.0, 1.0]],
        [[f32::MAX, f32::MAX, 0.0], [-f32::MAX, -f32::MAX, 1.0]],
        [[3.4e38_f32; 3], [-f32::MAX; 3]],
        [[1.0e38_f32; 3], [-1.0e38_f32; 3]],
        [[f32::MAX, f32::MAX, f32::MAX], [-f32::MAX, -f32::MAX, 0.0]],
        [[f32::NAN; 3], [f32::NAN; 3]],
        [[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]],
    ] {
        assert!(
            JtPartitionBox::try_from(invalid).is_err(),
            "expected rejection for {invalid:?}"
        );
    }
}

#[test]
fn parse_jt9_partition_node_admits_empty_sentinel_and_refuses_inverted_bounds() {
    cadmpeg_core::decode::test_support::with_decode_context_over(
        &[],
        |_| {},
        |ctx| {
            for sentinel in [f32::MAX, 3.4e38_f32] {
                let empty = [
                    sentinel, sentinel, sentinel, -sentinel, -sentinel, -sentinel,
                ];
                let body = build_partition_body(1, "Proxy.jt", empty, empty);
                let parsed = parse_jt9_partition_node_body(ctx, &body)
                    .expect("no resource error")
                    .expect("empty proxy partition parses");
                assert_eq!(parsed.file_name, "Proxy.jt");
                assert!(parsed.transformed_bounds.bounds().is_none());
                assert!(matches!(
                    parsed.bounds,
                    JtPartitionBounds::Untransformed(JtPartitionBox::Empty(_))
                ));
            }
            let reserved = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let empty = [
                f32::MAX,
                f32::MAX,
                f32::MAX,
                -f32::MAX,
                -f32::MAX,
                -f32::MAX,
            ];
            let body = build_partition_body(0, "Proxy.jt", reserved, empty);
            let parsed = parse_jt9_partition_node_body(ctx, &body)
                .expect("no resource error")
                .expect("flag-0 partition with empty transformed bounds parses");
            assert!(matches!(
                parsed.bounds,
                JtPartitionBounds::Reserved(JtPartitionBox::Bounds(_))
            ));
            assert!(parsed.transformed_bounds.bounds().is_none());

            let bad = [2.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let body = build_partition_body(1, "Proxy.jt", bad, bad);
            assert!(parse_jt9_partition_node_body(ctx, &body)
                .expect("no resource error")
                .is_none());
        },
    );
}

#[test]
fn raw_u32_vec_frames_and_decodes_valid_lanes_and_refuses_truncation() {
    assert_eq!(frame_raw_u32_vec(&0_u32.to_le_bytes()), Some((0, 0, 4)));
    assert_eq!(
        decode_raw_u32_vec(&0_u32.to_le_bytes()),
        Some((Vec::new(), 4))
    );

    let words = [0x0000_0001_u32, 0x0000_0002, 0xffff_ffff];
    let mut raw = u32::try_from(words.len()).unwrap().to_le_bytes().to_vec();
    for word in words {
        raw.extend_from_slice(&word.to_le_bytes());
    }
    raw.extend_from_slice(&[0xaa, 0xbb]);
    assert_eq!(frame_raw_u32_vec(&raw), Some((3, 0, 16)));
    assert_eq!(
        decode_raw_u32_vec(&raw),
        Some((words.map(u32::cast_signed).to_vec(), 16))
    );

    assert!(frame_raw_u32_vec(&raw[..15]).is_none());
    assert!(decode_raw_u32_vec(&raw[..15]).is_none());
    assert!(frame_raw_u32_vec(&u32::MAX.to_le_bytes()).is_none());
    assert!(frame_raw_u32_vec(&[0, 0]).is_none());
}

#[test]
fn jt9_topology_frames_raw_u32_high_degree_mask_vectors() {
    for words in [
        vec![0x0000_0001_u32, 0, 0],
        vec![0x0000_0002_u32, 0, 0x1000_0000],
        vec![0xffff_ffff_u32, 0xffff_ffff, 0x0000_0001],
    ] {
        // 21 empty prefix Int32CDP2 packets
        let mut representation = vec![0_u8; 21 * 4];
        // Raw VecU32 high-degree mask vector
        representation.extend_from_slice(&u32::try_from(words.len()).unwrap().to_le_bytes());
        for word in &words {
            representation.extend_from_slice(&word.to_le_bytes());
        }
        // Two empty split packets
        representation.extend_from_slice(&[0_u8; 8]);
        // composite_hash + vertex_records_header (bindings = 10, q = [0; 4], tvc = 0)
        representation.extend_from_slice(&0x1234_5678_u32.to_le_bytes());
        representation.extend_from_slice(&10_u64.to_le_bytes());
        representation.extend_from_slice(&[0, 0, 0, 0]);
        representation.extend_from_slice(&0_u32.to_le_bytes());

        cadmpeg_core::decode::test_support::with_decode_context_over(
            &representation,
            |_| {},
            |ctx| {
                let frames = jt9_topology_packet_frames(
                    ctx,
                    &ArithmeticWorkBound::default(),
                    &representation,
                    10,
                )
                .expect("no resource error")
                .expect("raw VecU32 high-degree vector frames");
                assert_eq!(frames.len(), 24);
                assert_eq!(
                    frames[21],
                    (u32::try_from(words.len()).unwrap(), 0, 4 + 4 * words.len())
                );
                assert_eq!(frames[22], (0, 0, 4));
                assert_eq!(frames[23], (0, 0, 4));

                assert!(jt9_topology_packet_frames(
                    ctx,
                    &ArithmeticWorkBound::default(),
                    &representation,
                    11,
                )
                .expect("no resource error")
                .is_none());
            },
        );
    }
}
