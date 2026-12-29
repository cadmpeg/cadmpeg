// SPDX-License-Identifier: Apache-2.0
//! Tests for JT 9 raw counted `u32` high-degree face attribute mask vectors.

use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_test_support::bytes::push_fields;

use super::super::{display_jt_topology_packet_sequences, DisplayJtShapeLodElement};

#[test]
fn jt9_topology_packets_decode_raw_u32_high_degree_masks() {
    let mut representation = vec![0_u8; 21 * 4];
    let raw_words = [0x0000_0001_u32, 0x0000_0000, 0x0000_0002];
    representation.extend_from_slice(&3_u32.to_le_bytes());
    for word in raw_words {
        representation.extend_from_slice(&word.to_le_bytes());
    }
    representation.extend_from_slice(&[0_u8; 8]);
    push_fields(
        &mut representation,
        "u32:0x12345678 u64:10 00 00 00 00 u32:0",
    );

    let mut body = Vec::new();
    push_fields(&mut body, "u16:1 u16:1 u64:10 u16:2 u32:7 u16:2");
    body.extend_from_slice(&representation);
    let source_offset = 64_u64;
    let mut data = vec![
        0;
        cadmpeg_core::decode::index_from_u64(source_offset)
            .expect("fixture offset fits usize")
            + 25
    ];
    data.extend_from_slice(&body);
    let data_len = cadmpeg_core::decode::u64_from_index(data.len());
    let container = crate::container::Container {
        data: data.into(),
        layout: crate::container::test_modern_layout(1),
        entries: vec![crate::container::DirEntry {
            name: "/Root/UG_PART/DisplayJT".to_string(),
            region: crate::container::Region::Header,
            body: crate::container::DirEntryBody::File {
                offset: 0,
                len: data_len,
            },
        }],
        fastload_table: None,
        indexed_section_layouts: std::sync::OnceLock::new(),
        om_section_cache: std::sync::OnceLock::new(),
    };
    let elements = [DisplayJtShapeLodElement {
        id: "shape-lod".into(),
        segment: "segment".into(),
        ordinal: 0,
        object_type_id: [
            0xab, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb,
            0x59, 0x97,
        ]
        .into(),
        object_id: 1,
        object_base_type: super::super::super::ConstU8,
        body_byte_len: u32::try_from(body.len()).expect("fixture value fits u32"),
        body_sha256: Sha256Digest::digest(&[]),
        source_offset,
    }];
    let mut unread = super::super::DisplayJtUnreadReasons::default();
    let sequences = crate::test_support::with_decode_context(|ctx| {
        display_jt_topology_packet_sequences(
            ctx,
            &cadmpeg_jt::packets::ArithmeticWorkBound::default(),
            &container,
            &elements,
            &[],
            &mut unread,
        )
        .expect("compute display JT topology packet sequences")
    })
    .sequences;
    assert!(unread.losses().is_empty(), "{:?}", unread.losses());
    assert_eq!(sequences.len(), 1);
    assert_eq!(sequences[0].packets.len(), 24);
    assert_eq!(sequences[0].packets[21].codec, 0);
    assert_eq!(sequences[0].packets[21].value_count, 3);
    assert_eq!(sequences[0].packets[21].byte_len, 16);
    assert_eq!(
        sequences[0].packets[21].values,
        Some(raw_words.map(u32::cast_signed).to_vec())
    );
}
