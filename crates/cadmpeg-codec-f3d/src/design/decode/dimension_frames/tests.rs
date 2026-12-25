// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use super::{
    contiguous_i32_program, indexed_record_containing, parse_dimension_annotation_frame,
    parse_dimension_presentation_frame, recipe_record_prefix, FrameReferences, NullLocus,
};
use crate::design::test_support::{push_genesis_block, push_reference};
use crate::records::sketch_links::PersistentSubentityTag;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::ids::{EdgeId, FaceId};

use std::collections::{HashMap, HashSet};

const TEST_LINEAR_TOLERANCE: f64 = 1.0e-6;
/// The null locus of a stream whose type table registers no `AssetSettings`.
const UNREGISTERED: NullLocus =
    NullLocus(crate::design::decode::meta::AssetSettingsRegistration::Unregistered);

#[test]
fn dimension_recipe_uses_its_immediate_indexed_record_boundary() {
    let mut bytes = vec![0xaa; 5];
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"415");
    bytes.extend_from_slice(&40u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 17]);
    let recipe_offset = bytes.len();
    bytes.extend_from_slice(b"edge_recipe_data");
    bytes.extend_from_slice(&[0; 13]);
    let next_offset = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"423");
    bytes.extend_from_slice(&41u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 9]);

    assert_eq!(
        indexed_record_containing(&bytes, 5, bytes.len(), recipe_offset),
        Some((5, "415", 40, next_offset))
    );
    assert_eq!(
        indexed_record_containing(&bytes, 5, bytes.len(), next_offset + 11),
        Some((next_offset, "423", 41, bytes.len()))
    );
    assert_eq!(indexed_record_containing(&bytes, 6, bytes.len(), 7), None);
    assert_eq!(
        contiguous_i32_program(&[u8::MAX; 8], 0, 8),
        Some(vec![-1, -1])
    );
    assert_eq!(contiguous_i32_program(&[0; 7], 0, 7), None);

    let mut framed = vec![0; 11];
    framed.extend_from_slice(&[7, 8, 9]);
    framed.extend_from_slice(&16u32.to_le_bytes());
    let family_name_offset = framed.len();
    framed.extend_from_slice(b"edge_recipe_data");
    assert_eq!(
        recipe_record_prefix(&framed, 0, family_name_offset, 16),
        Some((11, &[7, 8, 9][..]))
    );
    framed[14..18].copy_from_slice(&15u32.to_le_bytes());
    assert_eq!(
        recipe_record_prefix(&framed, 0, family_name_offset, 16),
        None
    );
}

#[test]
fn standard_recipe_references_refuse_nested_items_and_token_text() {
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 4, 1] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    prefix.extend_from_slice(b"7");
    prefix.extend_from_slice(&[0; 4]);
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&331u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 8]);
    assert_eq!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 0).len(),
        1
    );
}

#[test]
fn counted_single_name_operands_keep_their_design_references_in_one_lane() {
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    let mut starts = Vec::new();
    for (token, references) in [(b"2", &[301i32, 302, 303][..]), (b"4", &[401i32][..])] {
        starts.push(1_000 + u64_from_index(prefix.len()));
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(token);
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix.extend_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
        for reference in references {
            prefix.extend_from_slice(&reference.to_le_bytes());
        }
        prefix.extend_from_slice(&0u32.to_le_bytes());
    }
    prefix.extend_from_slice(&0u32.to_le_bytes());
    let references = super::decode_recipe_references(&prefix, 1_000);
    assert_eq!(
        references
            .iter()
            .map(|reference| reference.design_reference)
            .collect::<Vec<_>>(),
        [301, 302, 303, 401]
    );
    assert_eq!(
        references
            .iter()
            .map(|reference| reference.operand_offset)
            .collect::<Vec<_>>(),
        [
            Some(starts[0]),
            Some(starts[0]),
            Some(starts[0]),
            Some(starts[1])
        ]
    );
    assert_eq!(
        crate::records::dimensions::reference_lanes(&references)
            .iter()
            .map(|lane| lane.len())
            .collect::<Vec<_>>(),
        [3, 1]
    );
    assert_eq!(
        crate::records::topology::face::prefix_operand_ordinals(&references),
        Some(vec![0, 0, 0, 1])
    );
    prefix[18..22].copy_from_slice(&3u32.to_le_bytes());
    let uncounted = super::decode_recipe_references(&prefix, 1_000);
    assert_eq!(
        uncounted
            .iter()
            .map(|reference| reference.design_reference)
            .collect::<Vec<_>>(),
        [301, 302, 303, 401]
    );
    assert!(uncounted
        .iter()
        .all(|reference| reference.operand_offset.is_none()));
}

#[test]
fn counted_recipe_operands_keep_every_name_in_one_operand_lane() {
    // Two operands: the first names its face once, the second three times.
    let name = |prefix: &mut Vec<u8>, lead: u32, token: &[u8], reference: u32| {
        prefix.extend_from_slice(&lead.to_le_bytes());
        prefix.extend_from_slice(&u32::try_from(token.len()).unwrap().to_le_bytes());
        prefix.extend_from_slice(token);
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&reference.to_le_bytes());
        prefix.extend_from_slice(&[0; 4]);
    };
    let packed = |prefix: &mut Vec<u8>, token: &[u8], reference: u32| {
        prefix.extend_from_slice(&u32::try_from(token.len()).unwrap().to_le_bytes());
        prefix.extend_from_slice(token);
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&reference.to_le_bytes());
        prefix.extend_from_slice(&[0; 4]);
    };
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    let first = prefix.len();
    name(&mut prefix, 1, b"2", 303);
    let second = prefix.len();
    name(&mut prefix, 3, b"4", 301);
    packed(&mut prefix, b"4", 316);
    packed(&mut prefix, b"10", 303);
    prefix.extend_from_slice(&[0; 4]);

    let references =
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000);
    let read: Vec<_> = references
        .iter()
        .map(|reference| {
            (
                reference.operand_offset,
                reference.token.as_str(),
                reference.design_reference,
            )
        })
        .collect();
    let (first, second) = (
        Some(1_000 + u64_from_index(first)),
        Some(1_000 + u64_from_index(second)),
    );
    assert_eq!(
        read,
        [
            (first, "2", 303),
            (second, "4", 301),
            (second, "4", 316),
            (second, "10", 303),
        ]
    );
    assert_eq!(
        crate::records::topology::face::prefix_operand_ordinals(&references),
        Some(vec![0, 1, 1, 1])
    );

    // A truncated second operand is not a counted frame.
    let mut short = prefix[..prefix.len() - 4].to_vec();
    short.truncate(short.len() - 4);
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&short, 0)
            .iter()
            .all(|reference| reference.operand_offset.is_none())
    );
}

#[test]
fn paired_recipe_references_refuse_operand_and_flattened_runs() {
    let mut prefix = vec![0; 10];
    for word in [1u32, 2, 1, 1] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    prefix.extend_from_slice(b"2");
    prefix.extend_from_slice(&[0; 4]);
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&305u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(b"2");
    prefix.extend_from_slice(&[0; 4]);
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&305u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 4]);
    assert_eq!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 0).len(),
        2
    );
}

#[test]
fn grouped_recipe_references_refuse_output_run() {
    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&4u32.to_le_bytes());
    for selector in 1u32..=4 {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&selector.to_le_bytes());
        prefix.extend_from_slice(b"2");
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&(300 + selector).to_le_bytes());
    }
    prefix.extend_from_slice(&[0; 4]);
    assert_eq!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 0).len(),
        4
    );
}

#[test]
fn dimension_recipe_decodes_ordered_persistent_reference_entries() {
    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&3u32.to_le_bytes());
    prefix.extend_from_slice(&4u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&2u32.to_le_bytes());
    let first_token_at = prefix.len();
    prefix.extend_from_slice(b"13");
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    let first_reference_at = prefix.len();
    prefix.extend_from_slice(&331u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());

    prefix.extend_from_slice(&2u32.to_le_bytes());
    let second_token_at = prefix.len();
    prefix.extend_from_slice(&[b'9', 0, 0, 0]);
    prefix.push(0);
    prefix.extend_from_slice(&2u32.to_le_bytes());
    let second_reference_at = prefix.len();
    prefix.extend_from_slice(&303u32.to_le_bytes());
    let third_reference_at = prefix.len();
    prefix.extend_from_slice(&304u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());

    let references =
        { crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000) };
    assert_eq!(references.len(), 3);
    assert_eq!(references[0].selector, 1);
    assert_eq!(references[0].selector_offset, 1_022);
    assert_eq!(references[0].token, "13");
    assert_eq!(
        references[0].token_offset,
        1_000 + u64_from_index(first_token_at)
    );
    assert_eq!(references[0].design_reference, 331);
    assert_eq!(
        references[0].design_reference_offset,
        1_000 + u64_from_index(first_reference_at)
    );
    assert_eq!(references[1].selector, 2);
    assert_eq!(references[1].selector_offset, 1_048);
    assert_eq!(references[1].token, "9");
    assert_eq!(
        references[1].token_offset,
        1_000 + u64_from_index(second_token_at)
    );
    assert_eq!(references[1].design_reference, 303);
    assert_eq!(
        references[1].design_reference_offset,
        1_000 + u64_from_index(second_reference_at)
    );
    assert_eq!(references[2].selector, 2);
    assert_eq!(references[2].token, "9");
    assert_eq!(references[2].design_reference, 304);
    assert_eq!(
        references[2].design_reference_offset,
        1_000 + u64_from_index(third_reference_at)
    );
    let suffix_at = prefix.len() - 4;
    prefix.splice(
        suffix_at..,
        [1u32, 1, 0, 0, 2, 401, 402, 0]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    assert_eq!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000),
        references
    );
    prefix.extend_from_slice(&[0; 2]);
    assert_eq!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000),
        references
    );
    let tags = [
        PersistentSubentityTag {
            id: "matching".into(),
            target: AttributeTarget::Face(
                FaceId::mint("test:model:face#face-b").expect("identity grammar"),
            ),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
        PersistentSubentityTag {
            id: "other".into(),
            target: AttributeTarget::Face(
                FaceId::mint("test:model:face#face-a").expect("identity grammar"),
            ),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![999],
            ordinal: 0,
        },
        PersistentSubentityTag {
            id: "alternate-face".into(),
            target: AttributeTarget::Face(
                FaceId::mint("test:model:face#face-c").expect("identity grammar"),
            ),
            selector: 2,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
        PersistentSubentityTag {
            id: "matching-edge".into(),
            target: AttributeTarget::Edge(
                EdgeId::mint("test:model:edge#edge-b").expect("identity grammar"),
            ),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
        PersistentSubentityTag {
            id: "alternate-edge".into(),
            target: AttributeTarget::Edge(
                EdgeId::mint("test:model:edge#edge-c").expect("identity grammar"),
            ),
            selector: 2,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
    ];
    let mut bound = references[0].clone();
    {
        crate::design::decode::dimension_frames::bind_recipe_reference_candidates(
            &mut bound, &tags, None,
        );
    };
    assert_eq!(
        bound.candidate_faces,
        [FaceId::mint("test:model:face#face-b").expect("identity grammar")]
    );
    assert_eq!(
        bound.candidate_edges,
        [EdgeId::mint("test:model:edge#edge-b").expect("identity grammar")]
    );
    assert_eq!(
        bound.alternate_selector_faces,
        [FaceId::mint("test:model:face#face-c").expect("identity grammar")]
    );
    assert_eq!(
        bound.alternate_selector_edges,
        [EdgeId::mint("test:model:edge#edge-c").expect("identity grammar")]
    );
    let stream_tags = [
        PersistentSubentityTag {
            id: "f3d:A/occurrence-0@design:persistent-subentity-tag#1".into(),
            target: AttributeTarget::Face(
                FaceId::mint("test:model:face#face-a").expect("identity grammar"),
            ),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
        PersistentSubentityTag {
            id: "f3d:B/occurrence-0@design:persistent-subentity-tag#1".into(),
            target: AttributeTarget::Face(
                FaceId::mint("test:model:face#face-b").expect("identity grammar"),
            ),
            selector: 1,
            token: cadmpeg_core::text::NonBlankString::new("13").unwrap(),
            token_integer: 0,
            discriminator: 0,
            design_references: vec![331],
            ordinal: 0,
        },
    ];
    {
        crate::design::decode::dimension_frames::bind_recipe_reference_candidates(
            &mut bound,
            &stream_tags,
            Some("f3d:A/occurrence-0@Asset/Design1/BulkStream.dat:dimension-recipe#1"),
        );
    };
    assert_eq!(
        bound.candidate_faces,
        [FaceId::mint("test:model:face#face-a").expect("identity grammar")]
    );
}

#[test]
fn dimension_recipe_decodes_signed_decimal_reference_tokens() {
    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&3u32.to_le_bytes());
    prefix.extend_from_slice(&4u32.to_le_bytes());

    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&2u32.to_le_bytes());
    prefix.extend_from_slice(b"-2");
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&301u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());

    prefix.extend_from_slice(&2u32.to_le_bytes());
    prefix.extend_from_slice(b"-1");
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&304u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&0u32.to_le_bytes());

    let references =
        { crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000) };
    assert_eq!(references.len(), 2);
    assert_eq!(references[0].selector, 1);
    assert_eq!(references[0].token, "-2");
    assert_eq!(references[0].design_reference, 301);
    assert_eq!(references[1].selector, 2);
    assert_eq!(references[1].token, "-1");
    assert_eq!(references[1].design_reference, 304);
}

#[test]
fn face_recipe_decodes_paired_packed_reference_runs() {
    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&2u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    let mut reference_offsets = Vec::new();
    for (ordinal, token) in b"23".iter().copied().enumerate() {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        if ordinal == 0 {
            prefix.push(token);
        } else {
            prefix.extend_from_slice(&1u32.to_le_bytes());
            prefix.push(token);
        }
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&2u32.to_le_bytes());
        reference_offsets.push(prefix.len());
        prefix.extend_from_slice(&305u32.to_le_bytes());
        prefix.extend_from_slice(&312u32.to_le_bytes());
        if ordinal == 1 {
            prefix.extend_from_slice(&0u32.to_le_bytes());
        }
    }

    let references =
        { crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000) };
    assert!(crate::design::decode::dimension_frames::is_paired_recipe_reference_frame(&prefix));
    assert_eq!(references.len(), 4);
    assert_eq!(
        references
            .iter()
            .map(|reference| (reference.selector, reference.token.as_str()))
            .collect::<Vec<_>>(),
        [(1, "2"), (1, "2"), (1, "3"), (1, "3")]
    );
    assert_eq!(
        references
            .iter()
            .map(|reference| reference.design_reference)
            .collect::<Vec<_>>(),
        [305, 312, 305, 312]
    );
    assert_eq!(
        references[0].design_reference_offset,
        1_000 + u64_from_index(reference_offsets[0])
    );
    assert_eq!(
        references[2].design_reference_offset,
        1_000 + u64_from_index(reference_offsets[1])
    );

    let second_operand_at = reference_offsets[0] + 8;
    let mut packed_second = prefix.clone();
    packed_second.drain(second_operand_at + 4..second_operand_at + 8);
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&packed_second, 1_000)
            .is_empty()
    );
    let mut invalid_header = prefix.clone();
    invalid_header[0] = 1;
    assert!(
        !crate::design::decode::dimension_frames::is_paired_recipe_reference_frame(&invalid_header)
    );

    let mut trailing = prefix.clone();
    trailing.extend_from_slice(&0u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&trailing, 1_000)
            .is_empty()
    );
    assert!(!crate::design::decode::dimension_frames::is_paired_recipe_reference_frame(&trailing));

    let mut mismatched_selector = prefix.clone();
    mismatched_selector[second_operand_at..second_operand_at + 4]
        .copy_from_slice(&2u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(
            &mismatched_selector,
            1_000,
        )
        .is_empty()
    );

    let second_run_at = reference_offsets[1];
    prefix[second_run_at..second_run_at + 4].copy_from_slice(&306u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000)
            .is_empty()
    );
    assert!(!crate::design::decode::dimension_frames::is_paired_recipe_reference_frame(&prefix));
}

#[test]
fn face_recipe_decodes_five_group_reference_sequence() {
    fn operand(prefix: &mut Vec<u8>, selector: u32, token: &str, references: &[u32]) {
        prefix.extend_from_slice(&selector.to_le_bytes());
        prefix.extend_from_slice(token.as_bytes());
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(
            &u32::try_from(references.len())
                .expect("synthetic reference count")
                .to_le_bytes(),
        );
        for reference in references {
            prefix.extend_from_slice(&reference.to_le_bytes());
        }
    }

    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&5u32.to_le_bytes());
    prefix.extend_from_slice(&2u32.to_le_bytes());
    operand(&mut prefix, 2, "-4", &[401, 402]);
    let first_operand_end = prefix.len();
    operand(&mut prefix, 3, "8", &[501]);

    let second_group_count_at = prefix.len();
    prefix.extend_from_slice(&1u32.to_le_bytes());
    operand(&mut prefix, 4, "-9", &[601, 602]);

    for (selector, token, reference) in [(5, "7", 701), (6, "-1", 801), (7, "0", 901)] {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        operand(&mut prefix, selector, token, &[reference]);
    }
    prefix.extend_from_slice(&0u32.to_le_bytes());

    let references =
        { crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000) };
    assert!(crate::design::decode::dimension_frames::is_grouped_recipe_reference_frame(&prefix));
    assert_eq!(
        references
            .iter()
            .map(|reference| {
                (
                    reference.selector,
                    reference.token.as_str(),
                    reference.design_reference,
                )
            })
            .collect::<Vec<_>>(),
        [
            (2, "-4", 401),
            (2, "-4", 402),
            (3, "8", 501),
            (4, "-9", 601),
            (4, "-9", 602),
            (5, "7", 701),
            (6, "-1", 801),
            (7, "0", 901),
        ]
    );
    assert_eq!(references[0].selector_offset, 1_022);
    assert_eq!(references[0].token_offset, 1_026);
    assert_eq!(references[0].design_reference_offset, 1_036);
    assert_eq!(references[1].design_reference_offset, 1_040);

    let mut wrong_first_group_count = prefix.clone();
    wrong_first_group_count[18..22].copy_from_slice(&3u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(
            &wrong_first_group_count,
            1_000,
        )
        .is_empty()
    );
    let mut wrong_group_count = prefix.clone();
    wrong_group_count[14..18].copy_from_slice(&4u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(
            &wrong_group_count,
            1_000
        )
        .is_empty()
    );
    let mut empty_group = prefix.clone();
    empty_group[second_group_count_at..second_group_count_at + 4]
        .copy_from_slice(&0u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&empty_group, 1_000)
            .is_empty()
    );
    let mut length_prefixed_token = prefix.clone();
    length_prefixed_token.splice(26..26, 2u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(
            &length_prefixed_token,
            1_000,
        )
        .is_empty()
    );
    let mut locally_terminated_operand = prefix.clone();
    locally_terminated_operand.splice(first_operand_end..first_operand_end, 0u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(
            &locally_terminated_operand,
            1_000,
        )
        .is_empty()
    );
    let mut trailing = prefix.clone();
    trailing.extend_from_slice(&0u32.to_le_bytes());
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&trailing, 1_000)
            .is_empty()
    );
    assert!(!crate::design::decode::dimension_frames::is_grouped_recipe_reference_frame(&trailing));
}

#[test]
fn face_recipe_decodes_dynamic_group_reference_sequence() {
    fn operand(prefix: &mut Vec<u8>, selector: u32, token: &str, reference: u32) {
        prefix.extend_from_slice(&selector.to_le_bytes());
        prefix.extend_from_slice(token.as_bytes());
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&reference.to_le_bytes());
    }

    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&4u32.to_le_bytes());
    for (selector, token, reference) in [
        (1, "97", 302),
        (2, "88", 302),
        (3, "10", 302),
        (1, "8", 302),
    ] {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        operand(&mut prefix, selector, token, reference);
    }
    prefix.extend_from_slice(&0u32.to_le_bytes());

    let references =
        { crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000) };
    assert!(crate::design::decode::dimension_frames::is_grouped_recipe_reference_frame(&prefix));
    assert_eq!(
        references
            .iter()
            .map(|reference| (
                reference.selector,
                reference.token.as_str(),
                reference.design_reference
            ))
            .collect::<Vec<_>>(),
        [
            (1, "97", 302),
            (2, "88", 302),
            (3, "10", 302),
            (1, "8", 302)
        ]
    );
}

#[test]
fn dimension_recipe_rejects_non_decimal_reference_tokens() {
    for token in [b"-".as_slice(), b"+1", b"1-"] {
        let mut prefix = vec![0; 10];
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&3u32.to_le_bytes());
        prefix.extend_from_slice(&4u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(
            &u32::try_from(token.len())
                .expect("synthetic token length")
                .to_le_bytes(),
        );
        prefix.extend_from_slice(token);
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&301u32.to_le_bytes());
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix.extend_from_slice(&0u32.to_le_bytes());

        assert!(
            crate::design::decode::dimension_frames::decode_recipe_references(&prefix, 1_000)
                .is_empty(),
            "accepted token {token:?}"
        );
    }
}

#[test]
fn dimension_annotation_frame_links_nullable_loci_to_governing_owner() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"298");
    bytes.extend_from_slice(&388u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for (reference, role) in [(0u32, 6u32), (354, 2), (376, 3)] {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    push_genesis_block(&mut bytes, 0x202);
    let annotation_byte_offset = bytes.len();
    bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    push_reference(&mut bytes, 390);
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for reference in [376u32, 354] {
        push_reference(&mut bytes, reference);
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&[0; 4]);
    let paired_byte_offset = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"287");
    bytes.extend_from_slice(&388u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    push_reference(&mut bytes, 201);
    bytes.extend_from_slice(&[0; 6]);
    bytes.resize(paired_byte_offset + 59, 0);

    let frame = parse_dimension_annotation_frame(
        &bytes,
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
    .expect("annotated dimension frame");
    assert_eq!(frame.companion_record_index, Some(383));
    assert_eq!(frame.governing_companion_record_index, 391);
    assert_eq!(frame.entity_genesis(), Some(0x202));
    assert_eq!(
        frame.annotation_byte_offset(),
        u64_from_index(annotation_byte_offset)
    );
    assert_eq!(
        frame.clone().into_draft().annotation_bytes,
        [0xaa, 0xbb, 0xcc]
    );
    assert_eq!(frame.operands()[0].geometry_record_index, None);
    assert_eq!(
        frame
            .clone()
            .into_draft()
            .return_members
            .iter()
            .map(|member| member.value.get())
            .collect::<Vec<_>>(),
        [376, 354]
    );
    assert_eq!(
        frame.paired_byte_offset(),
        u64_from_index(paired_byte_offset)
    );
    assert_eq!(frame.owner_reference, 201);

    let leading = parse_dimension_annotation_frame(
        &bytes,
        0,
        bytes.len(),
        None,
        &HashMap::from([(390, 391)]),
        FrameReferences {
            geometry_indices: &HashSet::from([354, 376]),
            sketch_entities: &HashSet::from([201]),
            null_locus: UNREGISTERED,
        },
    )
    .expect("scope-prefix dimension frame");
    assert_eq!(leading.companion_record_index, None);
    assert_eq!(leading.governing_owner_record_index, 390);
}

#[test]
fn dimension_presentation_frame_requires_registered_geometry_and_paired_sketch_header() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"314");
    bytes.extend_from_slice(&332u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (reference, role) in [(306u32, 1u32), (331, 0)] {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    let presentation_offset = bytes.len();
    bytes.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    let paired_offset = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"281");
    bytes.extend_from_slice(&332u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.push(1);
    bytes.extend_from_slice(&270u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 35]);

    let frame = parse_dimension_presentation_frame(
        &bytes,
        0,
        "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
        &HashSet::from([306, 331]),
        &HashSet::from([270]),
        &HashSet::from([281]),
    )
    .expect("direct dimension presentation frame");
    assert_eq!(frame.class_tag.as_str(), "314");
    assert_eq!(frame.record_index, 332);
    assert_eq!(frame.frame_length, u64_from_index(paired_offset));
    assert_eq!(
        frame.presentation_byte_offset,
        u64_from_index(presentation_offset)
    );
    assert_eq!(frame.presentation_bytes, [0xaa, 0xbb, 0xcc]);
    assert_eq!(frame.operands[0].geometry_record_index.get(), 306);
    assert_eq!(frame.operands[1].geometry_record_index.get(), 331);
    assert_eq!(frame.owner_reference, 270);

    assert!(parse_dimension_presentation_frame(
        &bytes,
        0,
        "6CCF41D5-40BE-48ED-A834-18F3EAED6C57",
        &HashSet::from([306]),
        &HashSet::from([270]),
        &HashSet::from([281])
    )
    .is_none());
}

/// A companion at offset 0 with payload at 58, owner record 10, a scope 12 at
/// offset 80 that lists record 55, and the header of record 55 at offset 70.
fn scope_member_fixture() -> (
    crate::records::parameters::DesignParameterCompanion,
    crate::records::feature::scope::DesignParameterScope,
    crate::records::decal::DesignRecordHeader,
) {
    let companion = crate::records::parameters::DesignParameterCompanion::unbound(
        "f3d:native:parameter-companion#11".into(),
        0,
        crate::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        11,
        10,
        std::num::NonZeroU64::MIN,
        42,
    );
    let scope = crate::records::feature::scope::DesignParameterScope::try_new(
        crate::records::feature::scope::DesignParameterScopeDraft {
            id: "f3d:native:parameter-scope#12".into(),
            byte_offset: 80,
            class_tag: crate::records::references::DesignClassTag::try_from("301".to_owned())
                .unwrap(),
            record_index: 12,
            frame_length: 200,
            kind_offset: 180,
            feature_ordinal: std::num::NonZeroU32::MIN,
            feature_ordinal_offset: 0,
            label: None,
            history_state_id: None,
            previous_history_state_id: None,
            previous_history_state_id_offset: None,
            reference_count_offset: 89,
            reference_members: crate::records::identity::ReferenceRun::from_columns(
                vec![55],
                vec![100],
                "reference_members",
            )
            .unwrap(),
            payload: crate::records::feature::scope::DesignFeatureKind::Extrude
                .try_into()
                .unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 280,
        }
        .with_fixture_layout(),
    )
    .unwrap();
    let header = crate::records::decal::DesignRecordHeader {
        id: "f3d:native:record-header#55".into(),
        record_index: 55,
        class_tag: crate::records::references::DesignClassTag::try_from("302".to_owned()).unwrap(),
        byte_offset: 70,
    };
    (companion, scope, header)
}

#[test]
fn companion_interval_ends_before_a_foreign_scope_member() {
    let (companion, scope, header) = scope_member_fixture();
    let scopes = [scope];
    let headers = [header];
    let admitted = super::CompanionBounds::new(std::iter::empty(), &[], &scopes, &headers)
        .interval(&companion, 100);
    assert_eq!(admitted, Some((58, 70)));
}

#[test]
fn companion_interval_ends_only_at_members_another_scope_lists() {
    let (companion, scope, header) = scope_member_fixture();
    let owner = crate::records::parameters::DesignParameterOwner::try_from(
        crate::records::parameters::DesignParameterOwnerWire {
            id: "f3d:native:design-parameter-owner#10".into(),
            byte_offset: 0,
            frame_length: 104,
            class_tag: crate::records::references::DesignClassTag::try_from("292".to_owned())
                .unwrap(),
            record_index: 10,
            scope_record_index: 12,
            local_ordinal: 0,
            evaluated_value: 1.0,
            evaluated_value_offset: 40,
            parameter_record_index: 12,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 11,
        },
    )
    .unwrap();
    let owners = [owner];
    let headers = [header];
    let mut other = scope.clone();
    other.id = "f3d:native:parameter-scope#13".into();
    other.record_index = 13;
    let shared = [scope.clone(), other];
    let owned = [scope];
    assert_eq!(
        super::CompanionBounds::new(std::iter::empty(), &owners, &owned, &headers)
            .interval(&companion, 100),
        Some((58, 80))
    );
    assert_eq!(
        super::CompanionBounds::new(std::iter::empty(), &owners, &shared, &headers)
            .interval(&companion, 100),
        Some((58, 70))
    );
}

#[test]
fn a_position_without_ordered_references_does_not_end_an_interval() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::identity::ReferenceRun;

    let (companion, _, _) = scope_member_fixture();
    // The payload runs on past the scope only to a typed dimension frame.
    let frame_after = [("f3d:native:dimension-frame#30", 300)];
    let frame_before = [("f3d:native:dimension-frame#30", 70)];
    let frame_elsewhere = [("f3d:other:dimension-frame#30", 300)];
    for (kind, members, interval, after, frames, payload, charged) in [
        ("Position", vec![], (58, 400), None, &[][..], (58, 22), 0),
        (
            "Position",
            vec![],
            (58, 400),
            None,
            &frame_after,
            (58, 342),
            1,
        ),
        (
            "Position",
            vec![],
            (58, 400),
            None,
            &frame_before,
            (58, 22),
            0,
        ),
        (
            "Position",
            vec![],
            (58, 400),
            None,
            &frame_elsewhere,
            (58, 22),
            0,
        ),
        (
            "Position",
            vec![55],
            (58, 80),
            Some((1, 80)),
            &[],
            (58, 22),
            0,
        ),
        (
            "Extrude",
            vec![55],
            (58, 80),
            Some((1, 80)),
            &[],
            (58, 22),
            0,
        ),
    ] {
        let mut scope = DesignParameterScope::empty(
            "f3d:native:parameter-scope#12",
            DesignFeatureKind::native(kind),
            12,
        );
        scope
            .try_edit(|draft| {
                draft.byte_offset = 80;
                draft.reference_count_offset = 89;
                draft.reference_members = ReferenceRun::unlocated(members);
                draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
                draft.layout_fixture_frame();
            })
            .unwrap();
        let scopes = [scope];
        let bounds = super::CompanionBounds::new(std::iter::empty(), &[], &scopes, &[]);
        assert_eq!(bounds.interval(&companion, 400), Some(interval), "{kind}");
        assert_eq!(bounds.after_record("f3d:native", 0), after, "{kind}");
        let lengths = std::collections::HashMap::from([("f3d:native".to_owned(), 400)]);
        let inputs = crate::design::decode::parameters::ParameterCompanionInputs {
            parameters: &[],
            owners: &[],
            scopes: &scopes,
            entities: &[],
            headers: &[],
            recipes: &[],
            stream_lengths: &lengths,
        };
        let bound = crate::design::decode::parameters::bind_parameter_companion_payloads(
            vec![companion.clone()],
            &inputs,
        );
        let bound = crate::design::decode::parameters::end_payloads_at_a_position(
            bound,
            &bounds,
            frames.iter().copied(),
        );
        let held = bound[0].payload().unwrap();
        assert_eq!((held.byte_offset(), held.byte_length()), payload, "{kind}");
        let passed = crate::design::decode::parameters::companions_past_a_position(&bound, &bounds);
        assert_eq!(passed.values().sum::<usize>(), charged, "{kind}");
    }
}

#[test]
fn an_offset_is_held_from_the_start_to_before_the_end_of_an_interval() {
    let offsets = [10, 20, 30];
    for (interval, held) in [
        (0..10, false),
        (0..11, true),
        (10..11, true),
        (11..20, false),
        (11..40, true),
        (31..40, false),
    ] {
        assert_eq!(
            super::holds_an_offset(&offsets, interval.clone()),
            held,
            "{interval:?}"
        );
    }
}

#[test]
fn dimension_annotation_interval_of_zero_bytes_has_no_frames() {
    use std::io::{Cursor, Write};
    use zip::CompressionMethod;

    const STREAM: &str = "FusionAssetName[Active]/Design1/BulkStream.dat";
    let companion = crate::records::parameters::DesignParameterCompanion::unbound(
        format!("{}:parameter-companion#0", crate::ids::native_scope(STREAM)),
        0,
        crate::records::references::DesignClassTag::try_from("408".to_owned()).unwrap(),
        11,
        10,
        std::num::NonZeroU64::MIN,
        42,
    );
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, stored);
    zip.start_file(STREAM, stored).unwrap();
    zip.write_all(&[0; 58]).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let companions = [companion];
        let inputs = super::DimensionDecodeInputs {
            scan,
            placements: &[],
            parameters: &[],
            owners: &[],
            companions: &companions,
            scopes: &[],
            headers: &[],
            points: &[],
            curves: &[],
        };
        let (admitted, past_a_position) =
            super::decode_dimension_annotation_frames(&inputs, &[]).unwrap();
        assert!(admitted.is_empty());
        assert!(past_a_position.is_empty());
    });
}

mod document_parameter;
mod loci;

#[test]
fn recipe_references_preserve_signed_design_keys_and_refuse_truncation() {
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 1, 2, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    prefix.extend_from_slice(b"37");
    for word in [0i32, 1, -73, 0, 0] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    let references = super::decode_recipe_references(&prefix, 0);
    assert_eq!(references.len(), 1);
    assert_eq!(references[0].design_reference, -73);
    let face = FaceId::mint("test:model:face#signed").unwrap();
    let tag = PersistentSubentityTag {
        id: "signed-key".into(),
        target: AttributeTarget::Face(face.clone()),
        selector: 2,
        token: cadmpeg_core::text::NonBlankString::new("37").unwrap(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![-73],
        ordinal: 0,
    };
    let mut bound = references[0].clone();
    super::bind_recipe_reference_candidates(&mut bound, &[tag], None);
    assert_eq!(bound.candidate_faces, [face]);
    for end in 0..prefix.len() {
        assert!(super::decode_recipe_references(&prefix[..end], 0).is_empty());
    }
}

#[test]
fn past_tags_answer_an_operand_that_no_current_tag_answers() {
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 1, 2, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    prefix.extend_from_slice(b"37");
    for word in [0i32, 1, 40, 0, 0] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    let names = super::decode_recipe_references(&prefix, 0);
    assert_eq!((names.len(), names[0].design_reference), (1, 40));
    let tag = |family: &str, face: &str, token: &str| {
        json::from_value::<PersistentSubentityTag>(cadmpeg_core::json!({
            "id": format!("f3d:design:{family}-subentity-tag#{face}:0"),
            "target": {"kind": "face", "value": format!("test:model:face#{face}")},
            "selector": 2,
            "token": token,
            "design_references": [40],
            "ordinal": 0,
        }))
        .unwrap()
    };
    let answer = |tags: &[PersistentSubentityTag], names: &[_]| {
        super::RecipeTags::new(tags)
            .answering("f3d:design:operand#1", names, Some(40))
            .matching(40)
            .map(|tag| tag.target.clone())
            .collect::<Vec<_>>()
    };
    let current = tag("persistent", "x", "37");
    let other = tag("persistent", "x", "38");
    let past = tag("past", "y", "37");
    let [x, y] = [current.target.clone(), past.target.clone()];
    // The names answer first, then the recipe reference alone.
    assert_eq!(answer(&[current, past.clone()], &names), [x.clone()]);
    assert_eq!(answer(&[other.clone(), past.clone()], &names), [y.clone()]);
    assert_eq!(answer(&[other, past.clone()], &[]), [x]);
    assert_eq!(answer(&[past], &[]), [y]);
}

#[test]
fn recipe_reference_retains_token_integer_and_joins_equal_pair() {
    for token_integer in [0u32, 4012, u32::MAX] {
        let mut prefix = vec![0; 10];
        for word in [1u32, 3, 4, 2, 2] {
            prefix.extend_from_slice(&word.to_le_bytes());
        }
        prefix.extend_from_slice(b"37");
        prefix.extend_from_slice(&token_integer.to_le_bytes());
        for word in [1i32, -73, 0, 0] {
            prefix.extend_from_slice(&word.to_le_bytes());
        }
        let mut references = super::decode_recipe_references(&prefix, 0);
        assert_eq!(references.len(), 1);
        let reference = &mut references[0];
        assert_eq!(reference.token_integer, token_integer);
        assert_eq!(reference.design_reference, -73);
        let wire = json::to_value(&*reference).unwrap();
        assert_eq!(wire.get("token_integer").is_none(), token_integer == 0);
        assert_eq!(
            json::from_value::<crate::records::dimensions::DesignRecipeReference>(wire).unwrap(),
            *reference
        );
        let face = FaceId::mint("test:model:face#pair").unwrap();
        let tag = PersistentSubentityTag {
            id: "pair".into(),
            target: AttributeTarget::Face(face.clone()),
            selector: 2,
            token: cadmpeg_core::text::NonBlankString::new("37").unwrap(),
            token_integer,
            discriminator: 0,
            design_references: vec![-73],
            ordinal: 0,
        };

        let wire = json::to_value(&tag).unwrap();
        assert_eq!(wire.get("token_integer").is_none(), token_integer == 0);
        assert_eq!(
            json::from_value::<PersistentSubentityTag>(wire).unwrap(),
            tag
        );
        let mut other_integer = tag.clone();
        other_integer.token_integer = token_integer.wrapping_add(1);
        let mut other_token = tag.clone();
        other_token.token = cadmpeg_core::text::NonBlankString::new("38").unwrap();
        super::bind_recipe_reference_candidates(reference, &[other_integer, other_token], None);
        assert!(reference.candidate_faces.is_empty());
        super::bind_recipe_reference_candidates(reference, &[tag], None);
        assert_eq!(reference.candidate_faces, [face]);
    }
}

#[test]
fn a_recipe_name_joins_only_the_tag_with_its_discriminator() {
    // The outer face and the bend face of a flange carry one token and the
    // same Design references.
    let words = [0_u32, 67_109_376];
    let mut prefix = vec![0; 10];
    for word in [1_u32, 3, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    for discriminator in words {
        for word in [1_u32, 1] {
            prefix.extend_from_slice(&word.to_le_bytes());
        }
        prefix.extend_from_slice(b"2");
        for word in [0, 2, 307, 309, discriminator] {
            prefix.extend_from_slice(&word.to_le_bytes());
        }
    }
    prefix.extend_from_slice(&[0; 4]);
    let mut references = super::decode_recipe_references(&prefix, 0);
    let read = references.iter().map(|reference| reference.discriminator);
    assert_eq!(read.collect::<Vec<_>>(), [0, 0, 67_109_376, 67_109_376]);
    assert_eq!(
        crate::records::topology::face::prefix_operand_ordinals(&references),
        Some(vec![0, 0, 1, 1])
    );
    let faces =
        ["test:model:face#outer", "test:model:face#bend"].map(|id| FaceId::mint(id).unwrap());
    let tags = [0, 1].map(|at: usize| PersistentSubentityTag {
        id: format!("tag-{at}"),
        target: AttributeTarget::Face(faces[at].clone()),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new("2").unwrap(),
        token_integer: 0,
        discriminator: words[at],
        design_references: vec![307, 309],
        ordinal: 0,
    });
    for (at, reference) in references.iter_mut().enumerate() {
        super::bind_recipe_reference_candidates(reference, &tags, None);
        assert_eq!(reference.candidate_faces, [faces[at / 2].clone()]);
    }
}

mod metadata;
mod null_locus;
mod null_owner_parameter;
mod registered_null_locus;
mod typed_spelling;
mod unscoped_owner;

#[test]
fn recipe_reference_unframed_token_integer_uses_the_complete_operand_frame() {
    for token in ["5", "-37", "15095"] {
        for integer in [
            0u32,
            4012,
            82_902_527,
            1_773_368_033,
            1_437_049_394,
            1_888_070_796,
            u32::MAX,
        ] {
            let mut prefix = vec![0; 10];
            for word in [1u32, 3, 2, 1, 1] {
                prefix.extend_from_slice(&word.to_le_bytes());
            }
            prefix.extend_from_slice(b"9");
            for word in [0i32, 1, -73, 0, 2] {
                prefix.extend_from_slice(&word.to_le_bytes());
            }
            prefix.extend_from_slice(token.as_bytes());
            prefix.extend_from_slice(&integer.to_le_bytes());
            for word in [1i32, -74, 0, 0] {
                prefix.extend_from_slice(&word.to_le_bytes());
            }
            let references = super::decode_recipe_references(&prefix, 100);
            assert_eq!(references.len(), 2, "{token} {integer}");
            assert_eq!(references[1].token, token);
            assert_eq!(references[1].token_integer, integer);
            assert_eq!(references[1].design_reference, -74);
            assert_eq!(references[1].selector, 2);
            for end in 0..prefix.len() {
                assert!(super::decode_recipe_references(&prefix[..end], 100).is_empty());
            }
        }
    }
}

#[test]
fn recipe_reference_suffix_accepts_counted_multi_entry_and_rejects_malformed() {
    let mut multi = Vec::new();
    for word in [
        3u32, 1, 0, 0, 2, 605, 610, 0, 1, 0, 0, 1, 610, 0, 1, 0, 0, 1, 646, 0,
    ] {
        multi.extend_from_slice(&word.to_le_bytes());
    }
    assert!(super::recipe_reference_suffix(&multi));

    let mut legacy_single = Vec::new();
    for word in [1u32, 1, 0, 0, 2, 538, 539, 0] {
        legacy_single.extend_from_slice(&word.to_le_bytes());
    }
    assert!(super::recipe_reference_suffix(&legacy_single));
    legacy_single.extend_from_slice(&[0, 0]);
    assert!(super::recipe_reference_suffix(&legacy_single));
    assert!(super::recipe_reference_suffix(&[0; 4]));

    // Rejections: zero count, zero ref, trailing nonzero, truncated, overflow count.
    assert!(!super::recipe_reference_suffix(&[0; 8]));
    let mut zero_ref = multi.clone();
    zero_ref[20..24].copy_from_slice(&0u32.to_le_bytes());
    assert!(!super::recipe_reference_suffix(&zero_ref));
    let mut bad_tail = multi.clone();
    *bad_tail.last_mut().unwrap() = 1;
    assert!(!super::recipe_reference_suffix(&bad_tail));
    assert!(!super::recipe_reference_suffix(&multi[..multi.len() - 4]));
    let mut huge_count = Vec::new();
    huge_count.extend_from_slice(&u32::MAX.to_le_bytes());
    huge_count.extend_from_slice(&[0; 24]);
    assert!(!super::recipe_reference_suffix(&huge_count));
    let mut multi_extra_two_zeros = multi.clone();
    multi_extra_two_zeros.extend_from_slice(&[0, 0]);
    assert!(!super::recipe_reference_suffix(&multi_extra_two_zeros));
}

/// The closing table of a recipe prefix with the Design references of each
/// name of each operand.
fn closing_table(operands: &[&[&[u32]]]) -> Vec<u8> {
    let word = |count: usize| u32::try_from(count).expect("small table");
    let mut words = vec![word(operands.len())];
    for names in operands {
        words.push(word(names.len()));
        for references in *names {
            words.extend([0, 0, word(references.len())]);
            words.extend_from_slice(references);
            words.push(0);
        }
    }
    words.into_iter().flat_map(u32::to_le_bytes).collect()
}

/// A standard recipe prefix of two operands with two names and one name.
fn two_operand_prefix(suffix: &[u8]) -> Vec<u8> {
    let mut prefix = vec![0; 10];
    for word in [1u32, 3, 2] {
        prefix.extend_from_slice(&word.to_le_bytes());
    }
    for names in [&[("6", 71i32), ("18", -72)][..], &[("2", 83)]] {
        prefix.extend_from_slice(&u32::try_from(names.len()).expect("few names").to_le_bytes());
        for (token, reference) in names {
            prefix.extend_from_slice(&u32::try_from(token.len()).expect("short").to_le_bytes());
            prefix.extend_from_slice(token.as_bytes());
            for word in [0, 1, *reference, 0] {
                prefix.extend_from_slice(&word.to_le_bytes());
            }
        }
    }
    prefix.extend_from_slice(suffix);
    prefix
}

#[test]
fn a_closing_table_can_hold_several_names_for_one_operand() {
    let table = closing_table(&[
        &[&[91, 97], &[91]],
        &[&[97]],
        &[&[91, 95, 97], &[95], &[97]],
    ]);
    assert!(super::recipe_reference_suffix(&table));

    for end in 0..table.len() {
        assert!(!super::recipe_reference_suffix(&table[..end]), "{end}");
    }
    for extra in 1..=8 {
        let mut long = table.clone();
        long.resize(table.len() + extra, 0);
        assert!(!super::recipe_reference_suffix(&long), "{extra}");
    }
    // Neither the operand count nor a name count may disagree with the rows.
    for (at, value) in [
        (0usize, 2u32),
        (0, 4),
        (4, 1),
        (4, 3),
        (4, 0),
        (4, u32::MAX),
    ] {
        let mut wrong = table.clone();
        wrong[at..at + 4].copy_from_slice(&value.to_le_bytes());
        assert!(!super::recipe_reference_suffix(&wrong), "{at} {value}");
    }
    // A closing name has no token, no token integer and no discriminator.
    for at in [8usize, 12, 28] {
        let mut wrong = table.clone();
        wrong[at..at + 4].copy_from_slice(&1u32.to_le_bytes());
        assert!(!super::recipe_reference_suffix(&wrong), "{at}");
    }
}

#[test]
fn a_closing_table_changes_no_name_of_the_recipe() {
    let plain = super::decode_recipe_references(&two_operand_prefix(&[0; 4]), 500);
    assert_eq!(
        plain
            .iter()
            .map(|name| (name.token.as_str(), name.design_reference))
            .collect::<Vec<_>>(),
        [("6", 71), ("18", -72), ("2", 83)]
    );
    assert_eq!(plain[0].operand_offset, plain[1].operand_offset);
    assert_ne!(plain[0].operand_offset, plain[2].operand_offset);

    for table in [
        closing_table(&[&[&[91, 97]]]),
        closing_table(&[&[&[91, 97], &[91]]]),
        closing_table(&[&[&[91, 97], &[91]], &[&[97]]]),
    ] {
        assert_eq!(
            super::decode_recipe_references(&two_operand_prefix(&table), 500),
            plain
        );
        let mut open = table.clone();
        open.extend_from_slice(&[0; 4]);
        assert!(super::decode_recipe_references(&two_operand_prefix(&open), 500).is_empty());
    }
}

#[test]
fn a_recipe_takes_named_faces_with_a_discriminator_where_it_joins_no_other() {
    use super::RecipeTags;
    use crate::records::dimensions::DesignRecipeReference;

    let tag = |attribute: u32, ordinal: u32, face: &str, discriminator| PersistentSubentityTag {
        id: format!("f3d:design:persistent-subentity-tag#{attribute}:{ordinal}"),
        target: AttributeTarget::Face(FaceId::mint(face).expect("identity grammar")),
        selector: 1,
        token: cadmpeg_core::text::NonBlankString::new("2").unwrap(),
        token_integer: 0,
        discriminator,
        design_references: vec![40],
        ordinal,
    };
    let mut name: DesignRecipeReference = json::from_value(cadmpeg_core::json!({
        "selector": 1, "selector_offset": 0, "token": "2", "token_offset": 8,
        "discriminator": 0x0400_0200, "design_reference": 40,
        "design_reference_offset": 13,
    }))
    .unwrap();
    // The attribute 2 holds a zero and a nonzero group.
    let tags = [
        tag(1, 0, "f3d:brep:entity#10", 0),
        tag(2, 0, "f3d:brep:entity#20", 0),
        tag(2, 1, "f3d:brep:entity#20", 0x0400_0200),
        tag(3, 0, "f3d:brep:entity#30", 0x0400_0100),
    ];
    let owner = "f3d:design:edge-operand#1";
    let all = RecipeTags::new(&tags);
    all.bind(&mut name, owner);
    let names = [name];
    let faces = |tags: &RecipeTags<'_>, names: &[DesignRecipeReference]| {
        tags.recipe_faces(40, names, owner)
            .iter()
            .map(|face| face.as_str().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(names[0].candidate_faces.len(), 1);
    assert_eq!(faces(&all, &names), ["f3d:brep:entity#10"]);
    let other = RecipeTags::new(&tags[1..]);
    assert_eq!(faces(&other, &names), ["f3d:brep:entity#20"]);
    assert!(faces(&other, &[]).is_empty());
}
