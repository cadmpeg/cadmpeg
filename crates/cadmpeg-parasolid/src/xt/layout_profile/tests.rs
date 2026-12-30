// SPDX-License-Identifier: Apache-2.0
//! Frame-boundary tests for the shared Parasolid fixed-record layout.

use crate::test_support::encoded_xmt;
use crate::test_support::transmit::counted_node;
use crate::xt::framing::{fixed_record_boundary, fixed_record_frames};

use super::ParasolidFixedLayout;

#[test]
fn member_of_feature_frame_with_an_owner_is_a_record_boundary() {
    let mut member = vec![0, 91, 0, 30, 0, 0, 0, 0, 0, 31, 0, 4];
    member.extend([0, 1].repeat(4));
    assert!(fixed_record_boundary(&ParasolidFixedLayout, &member, 0));
    member[10..12].copy_from_slice(&[0, 1]);
    assert!(!fixed_record_boundary(&ParasolidFixedLayout, &member, 0));
    assert!(!fixed_record_boundary(
        &ParasolidFixedLayout,
        &member[..19],
        0
    ));
}

#[test]
fn fixed_frame_requires_nonnull_identity_and_a_bounded_complete_span() {
    let mut bytes = vec![0xff; 9];
    bytes.extend_from_slice(&[0; 40]);
    bytes[9..13].copy_from_slice(&[0, 29, 0, 2]);
    let frame = fixed_record_frames(&ParasolidFixedLayout, &bytes, 9)
        .next()
        .unwrap();
    assert_eq!(u32::from(frame.xmt()), 2);
    assert_eq!(frame.end(), bytes.len());
    assert_eq!(frame.shift(), 0);
    assert!(fixed_record_frames(&ParasolidFixedLayout, &bytes[..48], 9)
        .next()
        .is_none());
    assert!(
        fixed_record_frames(&ParasolidFixedLayout, &bytes, usize::MAX)
            .next()
            .is_none()
    );
    for identity in [0_u16, 1] {
        bytes[11..13].copy_from_slice(&identity.to_be_bytes());
        assert!(fixed_record_frames(&ParasolidFixedLayout, &bytes, 9)
            .next()
            .is_none());
    }
}

#[test]
fn feature_frame_with_an_owner_is_a_record_boundary() {
    let mut feature = vec![
        0, 90, 0xff, 0, 11, 0, 0, 0, 115, 0, 104, 0, 2, 0, 105, 0, 3, 2, 0, 82,
    ];
    assert!(fixed_record_boundary(&ParasolidFixedLayout, &feature, 0));
    feature[11..13].copy_from_slice(&[0, 1]);
    assert!(!fixed_record_boundary(&ParasolidFixedLayout, &feature, 0));
}

#[test]
fn find_schema_declaration_matches_byte_scan_on_partition_and_deltas() {
    use crate::xt::record::FixedLayout;

    let header = super::TYPE_38_SCHEMA_HEADER;
    let mut stream = vec![0x00, 0x26, 0x0c, 0x01, 0x02];
    stream.extend_from_slice(header);
    stream.extend_from_slice(&[0x00, 0x26, 0x00]);
    stream.extend_from_slice(&header[..header.len() - 1]);
    stream.extend_from_slice(header);
    stream.extend_from_slice(&[0xaa, 0xbb]);

    let mut pos = 0;
    let mut fast = Vec::new();
    while let Some((at, end)) = ParasolidFixedLayout.find_schema_declaration(&stream, pos) {
        fast.push((at, end));
        pos = at + 1;
    }
    let expected: Vec<(usize, usize)> = (0..stream.len())
        .filter_map(|at| {
            ParasolidFixedLayout
                .schema_declaration_end(&stream, at)
                .map(|end| (at, end))
        })
        .collect();
    assert_eq!(fast, expected);
    assert_eq!(fast.len(), 2);
}

#[test]
fn a_tag_values_record_is_a_boundary_at_every_length() {
    let record = |count: usize, identity: u32, values: &[u32]| {
        let lane: Vec<u8> = values.iter().copied().flat_map(encoded_xmt).collect();
        counted_node(88, u32::try_from(count).unwrap(), identity, &lane)
    };
    for values in [vec![], vec![7, 40_000, 1], vec![5; 9_000]] {
        let bytes = record(values.len(), 30, &values);
        assert!(fixed_record_boundary(&ParasolidFixedLayout, &bytes, 0));
    }
    for bytes in [
        record(3, 30, &[7, 9]),
        record(2, 30, &[7, 0]),
        record(1, 1, &[7]),
        record(9_001, 30, &vec![5; 9_000]),
    ] {
        assert!(!fixed_record_boundary(&ParasolidFixedLayout, &bytes, 0));
    }
}
