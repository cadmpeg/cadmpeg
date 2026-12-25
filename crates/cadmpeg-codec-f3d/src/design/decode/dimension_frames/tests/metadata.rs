// SPDX-License-Identifier: Apache-2.0

use super::{
    parse_dimension_annotation_frame, push_genesis_block, push_reference, FrameReferences,
    UNREGISTERED,
};
use std::collections::{HashMap, HashSet};

fn annotation_bytes(genesis: Option<u64>) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    crate::test_support::indexed_header(&mut bytes, *b"298", 388);
    bytes.extend_from_slice(&[0; 8]);
    push_reference(&mut bytes, 3);
    for (reference, role) in [(0, 6u32), (354, 2), (376, 3)] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    if let Some(genesis) = genesis {
        push_genesis_block(&mut bytes, genesis);
    } else {
        push_reference(&mut bytes, 0);
    }
    bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    push_reference(&mut bytes, 390);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for reference in [376, 354] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[0; 4]);
    let paired = bytes.len();
    crate::test_support::indexed_header(&mut bytes, *b"287", 388);
    bytes.extend_from_slice(&[0; 8]);
    push_reference(&mut bytes, 201);
    bytes.extend_from_slice(&[0; 6]);
    (bytes, paired)
}

fn parse(
    bytes: &[u8],
) -> Option<cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame> {
    parse_dimension_annotation_frame(
        bytes,
        0,
        bytes.len(),
        Some(383),
        &HashMap::from([(390, 391)]),
        FrameReferences {
            geometry_indices: &HashSet::from([354, 376]),
            sketch_entities: &HashSet::from([201]),
            null_locus: UNREGISTERED,
        },
    )
}

#[test]
fn a_dimension_annotation_reads_its_members_beside_another_property() {
    for genesis in [None, Some(0x202)] {
        let (plain, _) = annotation_bytes(genesis);
        let extended = crate::test_support::with_another_property(&plain, 70);
        let added = u64::try_from(extended.len() - plain.len()).unwrap();
        let expected = parse(&plain).unwrap();
        let frame = parse(&extended).expect("annotation with another property");
        assert_eq!(frame.entity_genesis(), genesis);
        assert_eq!(
            frame.annotation_byte_offset(),
            expected.annotation_byte_offset() + added
        );
        assert_eq!(frame.annotation_bytes(), expected.annotation_bytes());
        assert_eq!(frame.operands(), expected.operands());
        assert_eq!(frame.governing_owner_record_index, 390);
        let wire = cadmpeg_core::serde_erase::json::to_value(&frame).unwrap();
        let read: cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame =
            cadmpeg_core::serde_erase::json::from_value(wire).unwrap();
        assert_eq!(read, frame);
    }
}
