// SPDX-License-Identifier: Apache-2.0

use std::collections::HashSet;
use std::num::NonZeroU32;

use cadmpeg_core::decode::u64_from_index;

use crate::design::dimensions::container_only_dimension_companions;
use crate::layout::dimension_annotation_absent_metadata as absent_metadata;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand,
};
use crate::records::identity::Located;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const CONTAINER: u32 = 10;
const GOVERNED: u32 = 20;

/// A frame with the null locus and one measured member, in the payload of
/// companion `CONTAINER`, that governs the dimension of companion `GOVERNED`.
/// `reference` is the length of each reference: 11 or 51.
fn frame(reference: u64) -> DesignDimensionAnnotationFrame {
    let base = 100;
    let operand = |ordinal: u64| base + 24 + ordinal * (reference + 4);
    let annotation_byte_offset = operand(2) + u64_from_index(absent_metadata::LEN);
    let governing_owner_reference_offset = annotation_byte_offset + 2 + 1;
    let draft = DesignDimensionAnnotationFrameDraft {
        id: format!("{STREAM}:design-dimension-annotation-frame#{base}"),
        companion_record_index: Some(CONTAINER),
        governing_companion_record_index: GOVERNED,
        byte_offset: base,
        class_tag: "257".to_owned().try_into().unwrap(),
        record_index: 3,
        frame_length: 400,
        operands: [None, NonZeroU32::new(11)]
            .into_iter()
            .zip(0..)
            .map(
                |(geometry_record_index, ordinal)| DesignDimensionAnnotationOperand {
                    geometry_record_index,
                    geometry_reference_offset: operand(ordinal) + 1,
                    role: 1,
                    role_offset: operand(ordinal) + reference,
                },
            )
            .collect(),
        entity_genesis: None,
        metadata_absent: true,
        annotation_bytes: vec![7, 8],
        annotation_byte_offset,
        governing_owner_record_index: 4,
        governing_owner_reference_offset,
        return_members: vec![Located {
            value: NonZeroU32::new(11).unwrap(),
            offset: governing_owner_reference_offset + reference + 4,
        }],
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: base + 400,
        owner_reference: 5,
        owner_reference_offset: base + 420,
    };
    if reference == 11 {
        DesignDimensionAnnotationFrame::try_new(draft).unwrap()
    } else {
        DesignDimensionAnnotationFrame::try_new_typed(draft, 0).unwrap()
    }
}

#[test]
fn a_companion_that_holds_a_plain_frame_of_another_dimension_is_a_container() {
    assert_eq!(
        container_only_dimension_companions(&[], &[], &[frame(11)], &[], &[]),
        HashSet::from([(STREAM, CONTAINER)])
    );
}

#[test]
fn a_companion_that_holds_a_typed_frame_keeps_its_own_dimension_payload() {
    assert!(container_only_dimension_companions(&[], &[], &[frame(51)], &[], &[]).is_empty());
}
