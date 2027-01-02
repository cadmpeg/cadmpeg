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
    parse_dimension_annotation_frame, parse_dimension_presentation_frame, FrameReferences,
    NullLocus,
};
use crate::design::test_support::{push_genesis_block, push_reference};
use cadmpeg_f3d_native::records::sketch_links::PersistentSubentityTag;
use cadmpeg_ir::attributes::AttributeTarget;
use cadmpeg_ir::ids::FaceId;

use std::collections::{HashMap, HashSet};

const TEST_LINEAR_TOLERANCE: f64 = 1.0e-6;
const UNREGISTERED: NullLocus =
    NullLocus(crate::design::decode::meta::AssetSettingsRegistration::Unregistered);

#[test]
fn counted_recipe_operands_keep_every_name_in_one_operand_lane() {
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
        cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals(&references),
        Some(vec![0, 1, 1, 1])
    );

    let mut short = prefix[..prefix.len() - 4].to_vec();
    short.truncate(short.len() - 4);
    assert!(
        crate::design::decode::dimension_frames::decode_recipe_references(&short, 0)
            .iter()
            .all(|reference| reference.operand_offset.is_none())
    );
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
fn grouped_recipe_prefix_predicate_skips_adjacent_recipes_run() {
    let mut prefix = vec![0; 10];
    // adjacent_recipes run: repeated count=0, count=1 with marked ref to 500
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.push(1);
    prefix.extend_from_slice(&500u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 6]);
    // Grouped header (group_count = 4)
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&4u32.to_le_bytes());
    for (selector, token, reference) in [
        (1u32, "97", 302u32),
        (2, "88", 302),
        (3, "10", 302),
        (1, "8", 302),
    ] {
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&selector.to_le_bytes());
        prefix.extend_from_slice(token.as_bytes());
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&reference.to_le_bytes());
    }
    prefix.extend_from_slice(&0u32.to_le_bytes());
    assert!(!super::decode_recipe_references(&prefix, 1_000).is_empty());
    assert!(super::is_grouped_recipe_reference_frame(&prefix));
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

fn scope_member_fixture() -> (
    cadmpeg_f3d_native::records::parameters::DesignParameterCompanion,
    cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    cadmpeg_f3d_native::records::decal::DesignRecordHeader,
) {
    let companion = cadmpeg_f3d_native::records::parameters::DesignParameterCompanion::unbound(
        "f3d:native:parameter-companion#11".into(),
        0,
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned())
            .unwrap(),
        11,
        10,
        std::num::NonZeroU64::MIN,
        42,
    );
    let scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_new(
        cadmpeg_f3d_native::records::feature::scope::DesignParameterScopeDraft {
            id: "f3d:native:parameter-scope#12".into(),
            byte_offset: 80,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "301".to_owned(),
            )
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
            reference_members: cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                vec![55],
                vec![100],
                "reference_members",
            )
            .unwrap(),
            payload: cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude
                .try_into()
                .unwrap(),
            unclosed_construction_operand_groups: Vec::new(),
            deleted_members: None,
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "261".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 280,
        }
        .with_fixture_layout(),
    )
    .unwrap();
    let header = cadmpeg_f3d_native::records::decal::DesignRecordHeader {
        id: "f3d:native:record-header#55".into(),
        record_index: 55,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "302".to_owned(),
        )
        .unwrap(),
        byte_offset: 70,
    };
    (companion, scope, header)
}

#[test]
fn companion_interval_ends_only_at_members_another_scope_lists() {
    let (companion, scope, header) = scope_member_fixture();
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: "f3d:native:design-parameter-owner#10".into(),
            byte_offset: 0,
            frame_length: 104,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "292".to_owned(),
            )
            .unwrap(),
            record_index: 10,
            scope_record_index: 12,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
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
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::identity::ReferenceRun;

    let (companion, _, _) = scope_member_fixture();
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
        let mut scope = DesignParameterScope::try_empty(
            "f3d:native:parameter-scope#12",
            DesignFeatureKind::native(kind),
            12,
        )
        .unwrap();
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
        let passed = crate::design::decode::parameters::companions_past(
            &bound,
            &bounds,
            crate::design::decode::parameters::CompanionBoundary::Position,
        );
        assert_eq!(
            passed
                .values()
                .map(crate::loss::named_records::NamedRecords::count)
                .sum::<usize>(),
            charged,
            "{kind}"
        );
        for names in passed.values() {
            assert!(names.to_string().contains(bound[0].id()));
        }
    }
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
            json::from_value::<cadmpeg_f3d_native::records::dimensions::DesignRecipeReference>(
                wire
            )
            .unwrap(),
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
        cadmpeg_f3d_native::records::topology::face::prefix_operand_ordinals(&references),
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

mod grouped_prefix;
mod metadata;
mod null_locus;
mod null_owner_parameter;
mod own_radius;
mod registered_frame;
mod registered_null_locus;
mod unscoped_owner;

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
    use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;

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

#[test]
fn recipe_envelope_reads_the_program_after_the_family_name_and_reads_only_whole_words() {
    let mut bytes = vec![0u8; 23];
    bytes[11..15].copy_from_slice(&4u32.to_le_bytes());
    bytes[15..19].copy_from_slice(b"name");
    bytes[19..23].copy_from_slice(&7i32.to_le_bytes());
    let kept = super::recipe_envelope(&bytes, 0, 15, 4, 23).unwrap();
    assert_eq!(kept.prefix_offset, 11);
    assert!(kept.prefix_bytes.is_empty());
    assert!(kept.references.is_empty());
    assert_eq!(kept.program_at, 19);
    assert_eq!(kept.program, vec![7]);
    assert!(super::recipe_envelope(&bytes, 0, 15, 4, 22).is_none());
}

#[test]
fn one_reference_per_operand_skips_an_adjacent_recipes_run() {
    let mut prefix = vec![0; 10];
    prefix.extend_from_slice(&0u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.push(1);
    prefix.extend_from_slice(&500u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 6]);
    // The header of the standard form.
    prefix.extend_from_slice(&1u32.to_le_bytes());
    prefix.extend_from_slice(&3u32.to_le_bytes());
    prefix.extend_from_slice(&1u32.to_le_bytes());
    assert!(super::is_standard_recipe_reference_frame(&prefix));
    assert!(super::one_reference_per_operand(&prefix, &[]));
}
