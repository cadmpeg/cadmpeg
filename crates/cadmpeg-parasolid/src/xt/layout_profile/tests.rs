// SPDX-License-Identifier: Apache-2.0
//! Frame-boundary tests for the shared Parasolid fixed-record layout.

use crate::xt::framing::{fixed_record_boundary, fixed_record_candidates};
use crate::xt::node_kind::NodeKind;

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
    let frame =
        fixed_record_candidates(&ParasolidFixedLayout, &bytes, 9, NodeKind::Point)[0].unwrap();
    assert_eq!(u32::from(frame.xmt()), 2);
    assert_eq!(frame.end(), bytes.len());
    assert_eq!((frame.shift(), frame.payload_shift()), (0, 0));
    assert!(
        fixed_record_candidates(&ParasolidFixedLayout, &bytes[..48], 9, NodeKind::Point)
            .iter()
            .all(Option::is_none)
    );
    assert!(
        fixed_record_candidates(&ParasolidFixedLayout, &bytes, usize::MAX, NodeKind::Point)
            .iter()
            .all(Option::is_none)
    );
    for identity in [0_u16, 1] {
        bytes[11..13].copy_from_slice(&identity.to_be_bytes());
        assert!(
            fixed_record_candidates(&ParasolidFixedLayout, &bytes, 9, NodeKind::Point)
                .iter()
                .all(Option::is_none)
        );
    }
}

#[test]
fn feature_frame_with_an_owner_is_a_record_boundary() {
    // An escaped identity, the node id, four references, the type byte and the first member.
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
