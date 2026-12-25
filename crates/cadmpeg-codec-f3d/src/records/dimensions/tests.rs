// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use crate::records::{
    dimensions::{
        DesignDimensionAnnotationFrame as Frame, DesignDimensionAnnotationFrameDraft as Draft,
        DesignDimensionAnnotationOperand as Operand,
    },
    identity::Located,
};
use std::num::NonZeroU32;

fn locus_group(state: u32, count: usize) -> super::DesignDimensionLocusGroup {
    super::DesignDimensionLocusGroup {
        id: "locus-group".into(),
        companion_record_index: 2,
        byte_offset: 100,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 3,
        frame_length: 200,
        loci: (0..count)
            .map(|index| super::DesignDimensionLocus {
                returned: Located {
                    value: 30 + u32::try_from(index).expect("fixture value fits u32"),
                    offset: 140 + u64_from_index(index) * 8,
                },
                geometry_record_index: 10 + u32::try_from(index).expect("fixture value fits u32"),
                geometry_reference_offset: 120 + u64_from_index(index) * 8,
                role: 1,
                role_offset: 124 + u64_from_index(index) * 8,
            })
            .collect(),
        owner_reference: 4,
        owner_reference_offset: 180,
        owner_role: 1,
        owner_role_offset: 184,
        state,
        state_offset: 188,
        next_class_tag: "259".to_owned().try_into().unwrap(),
        next_record_index: 5,
        next_byte_offset: 300,
    }
}

#[test]
fn dimension_locus_group_borrowed_wire_matches_owned_wire_bytes() {
    for (state, count) in [(0, 0), (0x8000_0001, 1), (0x0000_1010, 3)] {
        let group = locus_group(state, count);
        let owned = super::DesignDimensionLocusGroupWire::from(group.clone());
        assert_eq!(json::to_vec(&group).unwrap(), json::to_vec(&owned).unwrap());
        assert_eq!(
            json::from_slice::<super::DesignDimensionLocusGroup>(&json::to_vec(&group).unwrap())
                .unwrap(),
            group
        );
    }
}

#[test]
fn dimension_locus_group_native_retained_limit_refuses_before_clone() {
    let group = locus_group(0x1010, 3);
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:locus-group#0",
        &group,
        "design_parameter_scopes",
        &super::DIMENSION_LOCUS_GROUP_CLONE_COUNT,
    );
}

fn draft(base: u64) -> Draft {
    Draft {
        id: "annotation".into(),
        companion_record_index: None,
        governing_companion_record_index: 2,
        byte_offset: base,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 3,
        frame_length: 300,
        operands: [0, 10, 11, 10]
            .into_iter()
            .enumerate()
            .map(|(ordinal, index)| Operand {
                geometry_record_index: NonZeroU32::new(index),
                geometry_reference_offset: base + 25 + u64_from_index(ordinal) * 15,
                role: 1,
                role_offset: base + 35 + u64_from_index(ordinal) * 15,
            })
            .collect(),
        entity_genesis: Some(0),
        metadata_absent: false,
        annotation_bytes: vec![7, 8],
        annotation_byte_offset: base + 141,
        governing_owner_record_index: 4,
        governing_owner_reference_offset: base + 144,
        return_members: [10, 10, 11]
            .into_iter()
            .enumerate()
            .map(|(ordinal, index)| Located {
                value: NonZeroU32::new(index).unwrap(),
                offset: base + 159 + u64_from_index(ordinal) * 11,
            })
            .collect(),
        paired_class_tag: "259".to_owned().try_into().unwrap(),
        paired_byte_offset: base + 300,
        owner_reference: 5,
        owner_reference_offset: base + 320,
    }
}

#[test]
fn annotation_frame_borrowed_wire_matches_owned_wire_bytes() {
    for companion in [None, Some(1)] {
        let mut input = draft(100);
        input.companion_record_index = companion;
        let frame = Frame::try_new(input)
            .map_err(|error| error.to_string())
            .unwrap();
        let owned = super::DesignDimensionAnnotationFrameWire::from(frame.clone());
        assert_eq!(json::to_vec(&frame).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn annotation_frame_native_retained_limit_refuses_before_clone() {
    let frame = Frame::try_new(draft(100))
        .map_err(|error| error.to_string())
        .unwrap();
    crate::test_support::native_fixture::assert_nested_native_retained_limit(
        "f3d:native:annotation-frame#0",
        &frame,
        "design_parameter_scopes",
        &super::DIMENSION_ANNOTATION_CLONE_COUNT,
    );
}

fn locus_pair(has_first: bool) -> super::DesignDimensionLocusPair {
    let prefix = if has_first { 40 } else { 25 };
    super::DesignDimensionLocusPair::try_new(super::DesignDimensionLocusPairDraft {
        id: "f3d:native:locus-pair#0".into(),
        companion_record_index: 2,
        governing_companion_record_index: 3,
        byte_offset: 100,
        class_tag: "256".to_owned().try_into().unwrap(),
        record_index: 4,
        frame_length: 100,
        opaque_index: has_first.then_some(Located {
            value: 7,
            offset: 135,
        }),
        loci: [
            Operand {
                geometry_record_index: has_first.then(|| NonZeroU32::new(7).unwrap()),
                geometry_reference_offset: 100 + prefix,
                role: 1,
                role_offset: 110 + prefix,
            },
            Operand {
                geometry_record_index: NonZeroU32::new(8),
                geometry_reference_offset: 115 + prefix,
                role: 2,
                role_offset: 125 + prefix,
            },
        ],
        kind_mask: None,
        paired_class_tag: "257".to_owned().try_into().unwrap(),
        paired_byte_offset: 200,
    })
    .unwrap()
}

#[test]
fn dimension_locus_pair_borrowed_wire_matches_owned_wire_bytes() {
    for record in [locus_pair(false), locus_pair(true)] {
        let owned = super::DesignDimensionLocusPairWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn dimension_locus_pair_native_retained_limit_refuses_before_record_clone() {
    let record = locus_pair(true);
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_dimension_locus_pairs",
        &super::DIMENSION_LOCUS_PAIR_CLONE_COUNT,
    );
}
