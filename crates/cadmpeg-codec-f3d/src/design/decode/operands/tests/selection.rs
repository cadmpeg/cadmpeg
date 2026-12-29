// SPDX-License-Identifier: Apache-2.0
use super::compact_identity;
use crate::test_support::operand_group_frame;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::topology::construction::{
    DesignConstructionOperandGroupFrameDraft, DesignConstructionOperandRole,
};

use crate::design::decode::operands::entity_selections::parse_entity_selection_operand;

use crate::design::decode::operands::sketch_profiles::parse_sketch_profile;
use crate::design::decode::operands::sketch_profiles::parse_sketch_profile_region_selection;

use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::entity_header::DesignEntityHeader;
use cadmpeg_f3d_native::records::entity_header::DESIGN_MODULE_SKETCH;

use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupFrame;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;

#[test]
fn sketch_profile_frame_resolves_its_decimal_entity_suffix() {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"308");
    bytes.extend_from_slice(&100u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&103u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "e72ed0d8-58b4-4b8e-800d-5eaeea9c0c4b");
    lp_utf16(&mut bytes, "172");
    let tail_at = bytes.len();
    bytes.extend_from_slice(&[0; 94]);
    let paired_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"259");
    bytes.extend_from_slice(&100u32.to_le_bytes());
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "308".to_owned(),
        )
        .unwrap(),
        record_index: 100,
    };
    let entity = DesignEntityHeader {
        id: "f3d:Design/BulkStream.dat:entity#172".into(),
        byte_offset: 1000,

        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_172".to_owned(),
        )
        .expect("valid entity ID"),
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "269".to_owned(),
        )
        .unwrap(),
        optional_slot_present: false,
        registration: cadmpeg_f3d_native::records::entity_header::DesignEntityRegistration::new(
            Some(DESIGN_MODULE_SKETCH.to_owned()),
            Some(
                cadmpeg_f3d_native::records::entity_header::SketchHeaderReferences {
                    record_reference: Some(200),
                    record_reference_offset: 1010,
                    references: Vec::new(),
                },
            ),
            cadmpeg_f3d_native::records::identity::ReferenceRun::unlocated(Vec::new()),
        )
        .expect("valid module registration"),
    };

    let profile = parse_sketch_profile(
        &bytes,
        "f3d:Design/BulkStream.dat",
        4,
        &header,
        std::slice::from_ref(&entity),
    )
    .expect("sketch-profile operand");
    assert_eq!(profile.scope_reference_ordinal, 4);
    assert_eq!(profile.entity_id.suffix(), 172);
    assert_eq!(profile.entity_id.as_str(), "0_172");
    assert_eq!(profile.paired_byte_offset(), u64_from_index(paired_at));

    bytes.truncate(paired_at - 94);
    bytes[4..7].copy_from_slice(b"319");
    let mut compact_tail = vec![0; 93];
    compact_tail[0] = 1;
    compact_tail[8..12].copy_from_slice(&1u32.to_le_bytes());
    compact_tail[12] = 1;
    compact_tail[13..17].copy_from_slice(&500u32.to_le_bytes());
    compact_tail[41..45].copy_from_slice(&99u32.to_le_bytes());
    compact_tail[53..57].copy_from_slice(&99u32.to_le_bytes());
    compact_tail[57] = 1;
    compact_tail[58..62].copy_from_slice(&102u32.to_le_bytes());
    compact_tail[70] = 1;
    compact_tail[71..75].copy_from_slice(&101u32.to_le_bytes());
    compact_tail[82] = 1;
    compact_tail[83..87].copy_from_slice(&777u32.to_le_bytes());
    bytes.extend_from_slice(&compact_tail);
    let compact_paired_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"258");
    bytes.extend_from_slice(&100u32.to_le_bytes());
    let compact_header = DesignRecordHeader {
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "319".to_owned(),
        )
        .unwrap(),
        ..header
    };
    let compact = parse_sketch_profile(
        &bytes,
        "f3d:Design/BulkStream.dat",
        2,
        &compact_header,
        std::slice::from_ref(&entity),
    )
    .expect("compact sketch-profile operand");
    assert_eq!(compact.scope_reference_ordinal, 2);
    assert_eq!(
        compact.paired_byte_offset(),
        u64_from_index(compact_paired_at)
    );

    let legacy_header = DesignRecordHeader {
        class_tag: "272".to_owned().try_into().unwrap(),
        ..compact_header.clone()
    };
    let mut legacy_bytes = bytes[..tail_at].to_vec();
    legacy_bytes[4..7].copy_from_slice(b"272");
    legacy_bytes[22..26].copy_from_slice(&102u32.to_le_bytes());
    compact_tail[27..31].copy_from_slice(&0x41u32.to_le_bytes());
    compact_tail[58..62].copy_from_slice(&180u32.to_le_bytes());
    legacy_bytes.extend_from_slice(&compact_tail);
    indexed_header(&mut legacy_bytes, *b"262", 100);
    indexed_header(&mut legacy_bytes, *b"328", 101);
    indexed_header(&mut legacy_bytes, *b"432", 102);
    legacy_bytes.extend_from_slice(&[0; 10]);
    crate::test_support::push_marked_reference(&mut legacy_bytes, 100);
    legacy_bytes.extend_from_slice(&1u32.to_le_bytes());
    legacy_bytes.extend_from_slice(&1u32.to_le_bytes());
    legacy_bytes.extend_from_slice(&1u32.to_le_bytes());
    region_member(&mut legacy_bytes, 81, [0, 1, 1]);
    legacy_bytes.push(1);
    legacy_bytes.extend_from_slice(&0u32.to_le_bytes());
    indexed_header(&mut legacy_bytes, *b"299", 102);
    indexed_header(&mut legacy_bytes, *b"256", 180);
    let marker_payload = legacy_bytes.len();
    legacy_bytes.extend_from_slice(&[0; 18]);
    indexed_header(&mut legacy_bytes, *b"256", 181);

    let parse_legacy = |bytes: &[u8]| {
        parse_sketch_profile(
            bytes,
            "f3d:Design/BulkStream.dat",
            1,
            &legacy_header,
            std::slice::from_ref(&entity),
        )
    };
    let legacy = parse_legacy(&legacy_bytes).expect("legacy Sketch-profile operand");
    assert_eq!(legacy.entity_id, entity.entity_id);
    let selection = legacy.region_selection.expect("nested selected region");
    assert_eq!(selection.record_index, 102);
    assert_eq!(selection.regions[0].members[0].curve_primary_id.get(), 81);
    legacy_bytes[marker_payload] = 1;
    assert!(parse_legacy(&legacy_bytes).is_none());

    bytes.truncate(tail_at);
    let mut omitted_ordinal_tail = vec![0; 89];
    omitted_ordinal_tail[0] = 1;
    omitted_ordinal_tail[8..12].copy_from_slice(&1u32.to_le_bytes());
    omitted_ordinal_tail[12] = 1;
    omitted_ordinal_tail[13..17].copy_from_slice(&500u32.to_le_bytes());
    omitted_ordinal_tail[41..45].copy_from_slice(&99u32.to_le_bytes());
    omitted_ordinal_tail[53] = 1;
    omitted_ordinal_tail[54..58].copy_from_slice(&102u32.to_le_bytes());
    omitted_ordinal_tail[66] = 1;
    omitted_ordinal_tail[67..71].copy_from_slice(&101u32.to_le_bytes());
    omitted_ordinal_tail[78] = 1;
    omitted_ordinal_tail[79..83].copy_from_slice(&777u32.to_le_bytes());
    bytes.extend_from_slice(&omitted_ordinal_tail);
    let omitted_paired_at = bytes.len();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"258");
    bytes.extend_from_slice(&100u32.to_le_bytes());
    let omitted = parse_sketch_profile(
        &bytes,
        "f3d:Design/BulkStream.dat",
        2,
        &compact_header,
        std::slice::from_ref(&entity),
    )
    .expect("omitted-ordinal sketch-profile operand");
    assert_eq!(
        omitted.paired_byte_offset(),
        u64_from_index(omitted_paired_at)
    );
}

#[test]
fn nested_entity_selection_member_retains_compact_and_expanded_identities() {
    let group = DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            id: "f3d:Design/BulkStream.dat:operand-group#90".into(),
            scope_record_index: 80,
            scope_reference_ordinal: 0,
            record_index: 90,
            byte_offset: 900,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "269".to_owned(),
            )
            .unwrap(),
            members: vec![cadmpeg_f3d_native::records::identity::Located {
                value: 100,
                offset: 926,
            }],
            lost_edge_references: Vec::new(),
            frame: DesignConstructionOperandGroupFrame::try_from(
                DesignConstructionOperandGroupFrameDraft {
                    trailing_records: vec![cadmpeg_f3d_native::records::identity::Located {
                        value: 200,
                        offset: 943,
                    }],
                    ..operand_group_frame(921, 971)
                },
            )
            .unwrap(),
            operand_role: DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5),
            role_offset: 953,

            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "265".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 1024,
        },
    )
    .unwrap();
    let record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "333".to_owned(),
        )
        .unwrap(),
        record_index: 100,
    };
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"333", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&103u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "53aa8ab4-194a-434b-bd52-8c6d761dc147");
    lp_utf16(&mut bytes, "8e685642-4d68-4909-96d0-0dd4437491b6");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    let serialization_form_at = bytes.len();
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[1, 0, 0]);
    indexed_header(&mut bytes, *b"265", 100);
    indexed_header(&mut bytes, *b"301", 101);
    indexed_header(&mut bytes, *b"446", 102);
    let identity_at = bytes.len();
    indexed_header(&mut bytes, *b"429", 103);
    bytes.extend_from_slice(&[0; 18]);
    bytes.extend_from_slice(&1331u64.to_le_bytes());
    bytes.extend_from_slice(&183u64.to_le_bytes());
    let next_at = bytes.len();
    indexed_header(&mut bytes, *b"311", 104);

    let operand = parse_entity_selection_operand(&bytes, &group, 0, &record)
        .expect("nested entity-selection frame");
    let wire = json::to_value(&operand).unwrap();
    assert!(wire.get("serialization_form").is_none());
    let mut form_one = bytes.clone();
    form_one[serialization_form_at..serialization_form_at + 4].copy_from_slice(&1u32.to_le_bytes());
    let form_one_operand = parse_entity_selection_operand(&form_one, &group, 0, &record).unwrap();
    let wire = json::to_value(&form_one_operand).unwrap();
    assert_eq!(wire["serialization_form"], 1);
    let restored: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_value(wire).unwrap();
    assert_eq!(restored, form_one_operand);
    form_one[serialization_form_at..serialization_form_at + 4].copy_from_slice(&2u32.to_le_bytes());
    assert!(parse_entity_selection_operand(&form_one, &group, 0, &record).is_none());
    assert_eq!(operand.primary_identity, 1331);
    assert_eq!(
        operand
            .secondary()
            .map(|secondary| secondary.identity.value),
        Some(183)
    );
    assert_eq!(
        operand.clone().into_draft().identity_record_offset,
        u64_from_index(identity_at)
    );
    assert_eq!(operand.next_byte_offset(), u64_from_index(next_at));

    let mut later_recipe = bytes.clone();
    let recipe_name_at = later_recipe.len() + 4;
    later_recipe.extend_from_slice(&16u32.to_le_bytes());
    later_recipe.extend_from_slice(b"edge_recipe_data");
    for value in [-1i32, -1, 2, 0, -1, 1, -1, 7] {
        later_recipe.extend_from_slice(&value.to_le_bytes());
    }
    indexed_header(&mut later_recipe, *b"311", 105);
    let recipe = cadmpeg_f3d_native::records::recipes::ConstructionRecipe {
        id: "f3d:Design/BulkStream.dat:construction-recipe#1".into(),
        byte_offset: u64_from_index(recipe_name_at),
        kind: cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind::Edge,
        design: None,
        recipe_index: 7,
        record_index: None,
    };
    assert!(parse_entity_selection_operand(&later_recipe, &group, 0, &record).is_some());
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let scope = cadmpeg_f3d_native::records::feature::scope::DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#80",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Fillet,
        80,
    )
    .unwrap();
    assert!(
        crate::design::decode::operands::recipe_operands::parse_edge_operand(
            &ctx,
            &later_recipe,
            &crate::design::test_support::indexed_record_offsets_for_test(&later_recipe),
            &scope,
            (0, &record),
            &[recipe],
            (Some(u64_from_index(later_recipe.len())), true),
        )
        .is_none()
    );

    for successor in [99u32, 114, u32::MAX] {
        let mut independent_successor = bytes[..next_at].to_vec();
        indexed_header(&mut independent_successor, *b"311", successor);
        let operand = parse_entity_selection_operand(&independent_successor, &group, 0, &record)
            .expect("expanded identity with independent successor");
        assert_eq!(operand.primary_identity, 1331);
        assert_eq!(operand.secondary().unwrap().identity.value, 183);
        assert_eq!(operand.next_record_index(), successor);
        assert_eq!(operand.next_byte_offset(), u64_from_index(next_at));
        let wire = json::to_vec(&operand).unwrap();
        let restored: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
            json::from_slice(&wire).unwrap();
        assert_eq!(restored, operand);
    }

    let mut compact = bytes[..identity_at].to_vec();
    indexed_header(&mut compact, *b"429", 103);
    compact.extend_from_slice(&[0; 10]);
    compact.extend_from_slice(&1331u64.to_le_bytes());
    let compact_next_at = compact.len();
    indexed_header(&mut compact, *b"311", 109);
    let compact_operand = parse_entity_selection_operand(&compact, &group, 0, &record)
        .expect("compact nested entity-selection frame");
    assert_eq!(compact_operand.primary_identity, 1331);
    assert_eq!(
        compact_operand
            .secondary()
            .map(|secondary| secondary.identity.value),
        None
    );
    assert_eq!(
        compact_operand.clone().into_draft().identity_record_offset,
        u64_from_index(identity_at)
    );
    assert_eq!(compact_operand.next_record_index(), 109);
    assert_eq!(
        compact_operand.next_byte_offset(),
        u64_from_index(compact_next_at)
    );

    let mut curve_identity = bytes[..identity_at].to_vec();
    indexed_header(&mut curve_identity, *b"429", 103);
    curve_identity.extend_from_slice(&[0; 10]);
    curve_identity.extend_from_slice(&77u64.to_le_bytes());
    curve_identity.extend_from_slice(&1331u64.to_le_bytes());
    curve_identity.extend_from_slice(&183u64.to_le_bytes());
    let curve_next_at = curve_identity.len();
    indexed_header(&mut curve_identity, *b"311", 104);
    let curve_operand = parse_entity_selection_operand(&curve_identity, &group, 0, &record)
        .expect("expanded Sketch-curve entity-selection frame");
    assert_eq!(curve_operand.primary_identity, 1331);
    assert_eq!(
        curve_operand
            .secondary()
            .map(|secondary| secondary.identity.value),
        Some(183)
    );
    assert_eq!(
        curve_operand
            .secondary()
            .and_then(|secondary| secondary.curve_identity)
            .map(|identity| identity.value),
        Some(77)
    );
    assert_eq!(
        curve_operand
            .secondary()
            .and_then(|secondary| secondary.curve_identity)
            .map(|identity| identity.offset),
        Some(u64_from_index(identity_at) + 21)
    );
    assert_eq!(
        curve_operand.next_byte_offset(),
        u64_from_index(curve_next_at)
    );

    let mut marked_curve_identity = bytes[..identity_at].to_vec();
    marked_curve_identity[4..7].copy_from_slice(b"288");
    indexed_header(&mut marked_curve_identity, *b"383", 103);
    marked_curve_identity.extend_from_slice(&[0; 9]);
    marked_curve_identity.push(1);
    marked_curve_identity.extend_from_slice(&[0; 12]);
    marked_curve_identity.extend_from_slice(&949u32.to_le_bytes());
    marked_curve_identity.extend_from_slice(&0u32.to_le_bytes());
    marked_curve_identity.extend_from_slice(&249u32.to_le_bytes());
    marked_curve_identity.extend_from_slice(&0u32.to_le_bytes());
    let marked_next_at = marked_curve_identity.len();
    indexed_header(&mut marked_curve_identity, *b"268", 104);
    let marked_record = DesignRecordHeader {
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "288".to_owned(),
        )
        .unwrap(),
        ..record
    };
    let marked_operand =
        parse_entity_selection_operand(&marked_curve_identity, &group, 0, &marked_record)
            .expect("marked Sketch-curve entity-selection frame");
    assert_eq!(marked_operand.primary_identity, 949);
    assert_eq!(
        marked_operand
            .secondary()
            .map(|secondary| secondary.identity.value),
        Some(249)
    );
    assert_eq!(
        marked_operand
            .secondary()
            .and_then(|secondary| secondary.curve_identity)
            .map(|identity| identity.value),
        None
    );
    assert_eq!(
        marked_operand.primary_identity_offset(),
        u64_from_index(identity_at) + 33
    );
    assert_eq!(
        marked_operand
            .secondary()
            .map(|secondary| secondary.identity.offset),
        Some(u64_from_index(identity_at) + 41)
    );
    assert_eq!(
        marked_operand.next_byte_offset(),
        u64_from_index(marked_next_at)
    );

    let mut followed_by_another_record = marked_curve_identity[..marked_next_at].to_vec();
    indexed_header(&mut followed_by_another_record, *b"268", 114);
    let followed =
        parse_entity_selection_operand(&followed_by_another_record, &group, 0, &marked_record)
            .expect("marked identity with an independent successor");
    assert_eq!(followed.next_record_index(), 114);
    assert_eq!(followed.secondary(), marked_operand.secondary());
    let wire = json::to_vec(&followed).unwrap();
    let restored: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_slice(&wire).unwrap();
    assert_eq!(restored, followed);

    let mut invalid_marked = marked_curve_identity.clone();
    invalid_marked[identity_at + 20] = 0;
    assert!(parse_entity_selection_operand(&invalid_marked, &group, 0, &marked_record).is_none());
}

fn region_member(bytes: &mut Vec<u8>, curve_primary_id: u32, incidence: [u32; 3]) {
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&curve_primary_id.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    for word in incidence {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 8]);
}

fn region_selection_frame() -> (Vec<u8>, usize, usize, usize) {
    let profile_record_index = 100;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"266", profile_record_index);
    indexed_header(&mut bytes, *b"263", profile_record_index + 1);
    indexed_header(&mut bytes, *b"259", profile_record_index + 2);
    let selection_at = bytes.len();
    indexed_header(&mut bytes, *b"327", profile_record_index + 3);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&profile_record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    region_member(&mut bytes, 70, [1, 1, 1]);
    let second_region_marker = bytes.len();
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    region_member(&mut bytes, 80, [0, 1, 2]);
    region_member(&mut bytes, 81, [0, 2, 2]);
    let terminator = bytes.len();
    bytes.extend_from_slice(&[0; 5]);
    indexed_header(&mut bytes, *b"261", profile_record_index + 3);
    (bytes, selection_at, second_region_marker, terminator)
}

mod counted_frames;
mod short_members;

fn region_loop(bytes: &mut Vec<u8>, ids: &[u32], exterior: u8) {
    bytes.extend_from_slice(&u32::try_from(ids.len()).unwrap().to_le_bytes());
    for id in ids {
        region_member(bytes, *id, [0, 1, 1]);
    }
    bytes.push(exterior);
}

fn atomic_region_frame(atomic_count: u32) -> (Vec<u8>, usize) {
    let profile_record_index = 100;
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"266", profile_record_index);
    indexed_header(&mut bytes, *b"263", profile_record_index + 1);
    indexed_header(&mut bytes, *b"259", profile_record_index + 2);
    indexed_header(&mut bytes, *b"327", profile_record_index + 3);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&profile_record_index.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    region_loop(&mut bytes, &[10, 11], 1);
    bytes.extend_from_slice(&atomic_count.to_le_bytes());
    let atomic_at = bytes.len();
    for ids in [[10, 12], [11, 12]] {
        bytes.extend_from_slice(&1u32.to_le_bytes());
        region_loop(&mut bytes, &ids, 1);
    }
    bytes.extend_from_slice(&1u32.to_le_bytes());
    region_loop(&mut bytes, &[20], 1);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    indexed_header(&mut bytes, *b"261", profile_record_index + 3);
    (bytes, atomic_at)
}

fn ring_ids(
    rings: &[&cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegion],
) -> Vec<Vec<u32>> {
    rings
        .iter()
        .map(|ring| {
            ring.members
                .iter()
                .map(|member| member.curve_primary_id.get())
                .collect()
        })
        .collect()
}

#[test]
fn sketch_profile_region_selection_reads_the_atomic_regions_of_each_region() {
    let (bytes, atomic_at) = atomic_region_frame(2);
    let selection =
        parse_sketch_profile_region_selection(&bytes, 100, 0).expect("profile-region selection");
    assert_eq!(
        selection
            .regions
            .iter()
            .map(|region| region.region_ordinal)
            .collect::<Vec<_>>(),
        [0, 1]
    );
    assert_eq!(
        selection
            .atomic_regions
            .iter()
            .map(|atomic| (atomic.region_ordinal, atomic.loop_count_offset))
            .collect::<Vec<_>>(),
        [
            (0, u64_from_index(atomic_at)),
            (0, u64_from_index(atomic_at + 4 + 4 + 80 + 1))
        ]
    );
    assert_eq!(
        ring_ids(&selection.resolution_regions().expect("member rings")),
        [vec![10, 12], vec![11, 12], vec![20]]
    );
}

#[test]
fn sketch_profile_region_member_retains_its_secondary_curve_identity() {
    use crate::layout::sketch_profile_region_member as member;
    let (mut bytes, selection_at, _, _) = region_selection_frame();
    let first_member =
        selection_at + crate::layout::sketch_profile_region_selection_prefix::LEN + 4;
    let secondary = first_member + member::CURVE_SECONDARY_ID;
    bytes[secondary..secondary + 4].copy_from_slice(&247u32.to_le_bytes());
    let selection = parse_sketch_profile_region_selection(&bytes, 100, 0).unwrap();
    let parsed = &selection.regions[0].members[0];
    assert_eq!(
        parsed.curve_secondary_id.map(std::num::NonZeroU32::get),
        Some(247)
    );
    let round_trip: cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileRegionMember =
        json::from_value(json::to_value(parsed).unwrap()).unwrap();
    assert_eq!(&round_trip, parsed);
    for zero in [
        member::ZERO_WORD_AFTER_PRIMARY,
        member::ZERO_WORD_AFTER_SECONDARY,
    ] {
        let mut invalid = bytes.clone();
        invalid[first_member + zero..first_member + zero + 4].copy_from_slice(&1u32.to_le_bytes());
        assert!(parse_sketch_profile_region_selection(&invalid, 100, 0).is_none());
    }
}

fn nested_selection_with_identity(identity: &[u8]) -> Vec<u8> {
    nested_selection_with_context(identity, "2b40eee7-408c-429b-9216-8b6f7e9a62c9")
}

fn nested_selection_with_context(identity: &[u8], context: &str) -> Vec<u8> {
    crate::design::test_support::nested_selection_envelope(
        *b"369",
        100,
        context,
        [*b"257", *b"306", *b"359", *b"360"],
        identity,
        *b"400",
        104,
    )
}

#[test]
fn a_compact_sketch_point_identity_round_trips_through_the_operand_record() {
    use cadmpeg_f3d_native::records::topology::entity_selection::{
        DesignEntitySelectionOperand, DesignEntitySelectionOperandDraft,
    };
    let frame = super::super::entity_selections::parse_entity_selection_frame_with(
        &nested_selection_with_identity(&compact_identity(265, 110)),
        100,
        0,
        "369",
        true,
    )
    .expect("compact sketch-point identity");
    let draft = DesignEntitySelectionOperandDraft {
        id: "f3d:Design/BulkStream.dat:design-entity-selection-operand#0".to_owned(),
        scope_record_index: 12,
        group_record_index: 50,
        group_member_ordinal: 0,
        record_index: frame.record_index,
        byte_offset: frame.byte_offset,
        class_tag: "369".to_owned().try_into().unwrap(),
        serialization_form: frame.serialization_form,
        asset_id: frame.asset_id.clone().try_into().unwrap(),
        asset_id_offset: frame.asset_id_offset,
        context_id: frame.context_id.clone().try_into().unwrap(),
        context_id_offset: frame.context_id_offset,
        identity_record_index: frame.identity_record_index,
        identity_record_offset: frame.identity_record_offset,
        primary_identity: frame.primary_identity,
        primary_identity_offset: frame.primary_identity_offset,
        secondary: frame.secondary,
        historical_edge_candidates: Vec::new(),
        historical_face_candidates: Vec::new(),
        resolved_edge_slot: None,
        next_record_index: frame.next_record_index,
        next_byte_offset: frame.next_byte_offset,
    };
    let operand = DesignEntitySelectionOperand::try_new(draft).expect("admitted operand");
    assert_eq!(operand.primary_identity_offset(), 250);
    assert_eq!(operand.secondary(), frame.secondary);
    assert_eq!(operand.next_record_index(), 104);
    assert_eq!(operand.next_byte_offset(), 266);
    let wire = json::to_value(&operand).unwrap();
    let reloaded: DesignEntitySelectionOperand = json::from_value(wire).unwrap();
    assert_eq!(reloaded, operand);
}

#[test]
fn sketch_region_companion_closes_before_a_later_face_recipe() {
    use crate::design::decode::operands;
    use crate::metastream::IndexedRecordOffsets;
    use cadmpeg_f3d_native::records::{
        feature::scope::{DesignFeatureKind, DesignParameterScope},
        recipes::{ConstructionRecipe, ConstructionRecipeKind},
    };

    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"347", 100);
    let paired_at = bytes.len();
    bytes.extend(region_selection_frame().0);
    indexed_header(&mut bytes, *b"423", 200);
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"face_recipe_data");
    for word in [0i32, -1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"306", 104);
    let selection = parse_sketch_profile_region_selection(&bytes, 100, paired_at).unwrap();
    assert!(selection.companion_byte_offset < u64_from_index(recipe_at));
    let scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:scope#1",
        DesignFeatureKind::Extrude,
        1,
    )
    .unwrap();
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:header#100".into(),
        record_index: 100,
        class_tag: "347".to_owned().try_into().unwrap(),
        byte_offset: 0,
    };
    let recipe = ConstructionRecipe {
        id: "f3d:Design/BulkStream.dat:recipe#200".into(),
        byte_offset: u64_from_index(recipe_at),
        kind: ConstructionRecipeKind::Face,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    crate::test_support::with_decode_context(|ctx| {
        assert!(operands::face_operand_frames::parse_face_operand(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            operands::face_operand_frames::FaceOperandFrame {
                scope: &scope,
                scope_reference_ordinal: 0,
                group_ownership: None,
                next_byte_offset: None,
                registered_frame: None,
                header: &header,
            },
            &[recipe],
        )
        .is_none());
    });
}

#[test]
fn compact_three_record_entity_selection_parses_round_trips_and_rejects_bad_tail() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"267", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(1);
    bytes.extend_from_slice(&102u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d");
    lp_utf16(&mut bytes, "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 11]);
    indexed_header(&mut bytes, *b"262", 100);
    bytes.extend_from_slice(&[0; 10]);
    indexed_header(&mut bytes, *b"328", 101);
    bytes.extend_from_slice(&[0; 8]);
    let identity_at = bytes.len();
    indexed_header(&mut bytes, *b"300", 102);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&7050u64.to_le_bytes());
    let next_at = bytes.len();
    indexed_header(&mut bytes, *b"267", 103);

    let group: DesignConstructionOperandGroup = json::from_value(cadmpeg_core::json!({
        "id": "f3d:Design/BulkStream.dat:group#99",
        "scope_record_index": 10,
        "scope_reference_ordinal": 0,
        "record_index": 99,
        "byte_offset": 1000,
        "class_tag": "291",
        "members": [100],
        "member_offsets": [1026],
        "frame": {
            "member_count_offset": 1021,
            "opaque_index": 1,
            "opaque_index_offset": 1072,
            "opaque_scalar": 0.0,
            "opaque_scalar_offset": 1076,
            "variant": false
        },
        "role": DesignOperandRole::ROLE_0X21.raw(),
        "role_offset": 1054,
        "paired_class_tag": "256",
        "paired_byte_offset": 1125
    }))
    .unwrap();
    let header = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: "267".to_owned().try_into().unwrap(),
        record_index: 100,
    };
    let operand =
        parse_entity_selection_operand(&bytes, &group, 0, &header).expect("compact 3-record");
    assert!(operand.is_compact_three_record());
    assert_eq!(operand.compact_identity(), Some(7050));
    assert_eq!(operand.primary_identity, 7050);
    assert_eq!(operand.secondary(), None);
    assert_eq!(operand.next_record_index(), 103);
    assert_eq!(operand.next_byte_offset(), u64_from_index(next_at));
    assert_eq!(
        operand.clone().into_draft().identity_record_offset,
        u64_from_index(identity_at)
    );
    let wire = json::to_vec(&operand).unwrap();
    let restored: cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand =
        json::from_slice(&wire).unwrap();
    assert_eq!(restored, operand);

    let mut bad_zero = bytes.clone();
    bad_zero[identity_at + 11] = 1;
    assert!(parse_entity_selection_operand(&bad_zero, &group, 0, &header).is_none());

    let mut bad_next = bytes[..next_at].to_vec();
    indexed_header(&mut bad_next, *b"267", 104);
    assert!(parse_entity_selection_operand(&bad_next, &group, 0, &header).is_none());

    let mut bad_ref = bytes;
    bad_ref[22..26].copy_from_slice(&103u32.to_le_bytes());
    assert!(parse_entity_selection_operand(&bad_ref, &group, 0, &header).is_none());
}
