// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;

use crate::design::decode::operands::body_recipes::body_recipe_operand_end;
use crate::design::decode::operands::body_recipes::body_recipe_prologue_end;
use crate::design::decode::operands::body_recipes::parse_body_recipe_operand;
use crate::design::decode::operands::body_recipes::unique_body_recipe;
use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;
use cadmpeg_f3d_native::records::decal::DesignRecordHeader;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipe;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_test_support::bytes::push_lp;

#[test]
fn class_367_body_recipe_operand_decodes_scale_member_frame() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"367", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&301u64.to_le_bytes());
    bytes.extend_from_slice(&33u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&103u64.to_le_bytes());
    bytes.extend_from_slice(&[0; 2]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "53aa8ab4-194a-434b-bd52-8c6d761dc147");
    lp_utf16(&mut bytes, "8e685642-4d68-4909-96d0-0dd4437491b6");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    indexed_header(&mut bytes, *b"264", 100);
    indexed_header(&mut bytes, *b"404", 101);
    indexed_header(&mut bytes, *b"416", 102);
    indexed_header(&mut bytes, *b"424", 103);
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"body_recipe_data");
    let next_at = bytes.len();
    indexed_header(&mut bytes, *b"280", 104);

    let group = DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            scope_reference_ordinal: 1,
            class_tag: "287".to_owned().try_into().unwrap(),
            paired_class_tag: "264".to_owned().try_into().unwrap(),
            ..crate::design::test_support::operand_group_draft(
                "f3d:Design/BulkStream.dat:operand-group#90".into(),
                80,
                90,
                crate::design::test_support::located_members(&[100], 21),
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
                    DesignOperandRole::BODIES_A,
                ),
            )
        },
    )
    .unwrap();
    let mut record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "367".to_owned(),
        )
        .unwrap(),
        record_index: 100,
    };
    let recipe = ConstructionRecipe {
        id: format!("f3d:Design/BulkStream.dat:construction-recipe#{recipe_at}"),
        byte_offset: u64_from_index(recipe_at),
        kind: ConstructionRecipeKind::Body,
        design: Some(
            cadmpeg_f3d_native::records::recipes::ConstructionRecipeDesign {
                id: cadmpeg_f3d_native::records::identity::RecordedValue {
                    value: "301".into(),
                    offset: 0,
                },
                selector: Some(
                    cadmpeg_f3d_native::records::recipes::ConstructionRecipeSelector {
                        value: 6,
                        byte_offset: 0,
                    },
                ),
            },
        ),
        recipe_index: 0,
        record_index: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
            value: 0,
            offset: 0,
        }),
    };

    let operand = parse_body_recipe_operand(&bytes, &group, 0, &record, &recipe)
        .expect("class-367 body recipe operand");
    assert_eq!(operand.references().len(), 1);
    assert_eq!(operand.references()[0].design_reference, 301);
    assert_eq!(operand.references()[0].form, 33);
    assert_eq!(
        operand
            .clone()
            .into_draft()
            .selector_tail
            .map(|tail| tail.value),
        Some([1, 0, 0, 0])
    );
    assert_eq!(
        operand
            .clone()
            .into_draft()
            .selector_tail
            .map(|tail| tail.offset),
        Some(208)
    );
    assert_eq!(operand.nested_record_index(), 103);
    assert_eq!(operand.next_byte_offset(), u64_from_index(next_at));

    for class_tag in ["365", "367", "387"] {
        bytes[4..7].copy_from_slice(class_tag.as_bytes());
        record.class_tag = class_tag.to_owned().try_into().unwrap();
        for form in [0u32, 1, 2, 7] {
            bytes[208..212].copy_from_slice(&form.to_le_bytes());
            let decoded = parse_body_recipe_operand(&bytes, &group, 0, &record, &recipe)
                .unwrap_or_else(|| panic!("class {class_tag}, form {form}"));
            assert_eq!(decoded.serialization_form(), Some(form));
            assert_eq!(decoded.references()[0].design_reference, 301);
            assert_eq!(decoded.nested_record_index(), 103);
            let losses = super::super::body_recipes::body_recipe_serialization_form_losses(
                std::slice::from_ref(&decoded),
            );
            let codes: Vec<_> = losses.iter().map(|loss| loss.code.local_code()).collect();
            let expected: &[&str] = if form > 1 {
                &["body-recipe.serialization-form-assumed"]
            } else {
                &[]
            };
            assert_eq!(codes, expected, "class {class_tag}, form {form}");
        }
    }
}

#[test]
fn body_recipe_envelope_uses_its_structural_record_boundary() {
    const RECORD_INDEX: u32 = 100;
    const NEXT_AT: usize = 70_000;
    const EARLY_RECIPE_AT: usize = 100;
    const LATE_RECIPE_AT: usize = NEXT_AT - 32;

    let mut bytes = Vec::new();
    for record_index in [
        RECORD_INDEX,
        RECORD_INDEX,
        RECORD_INDEX + 1,
        RECORD_INDEX + 2,
        RECORD_INDEX + 3,
    ] {
        indexed_header(&mut bytes, *b"365", record_index);
    }
    let prologue_end = bytes.len();
    bytes.resize(NEXT_AT, 0xaa);
    for recipe_at in [EARLY_RECIPE_AT, LATE_RECIPE_AT] {
        bytes[recipe_at..recipe_at + b"body_recipe_data".len()]
            .copy_from_slice(b"body_recipe_data");
    }
    indexed_header(&mut bytes, *b"311", RECORD_INDEX + 4);

    let header = DesignRecordHeader {
        id: "stream:record-100".into(),
        record_index: RECORD_INDEX,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "365".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
    };
    let early = ConstructionRecipe {
        id: "stream:recipe-early".into(),
        byte_offset: u64_from_index(EARLY_RECIPE_AT),
        kind: ConstructionRecipeKind::Body,
        design: None,
        recipe_index: 0,
        record_index: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
            value: 0,
            offset: 0,
        }),
    };
    let late = ConstructionRecipe {
        id: "stream:recipe-late".into(),
        byte_offset: u64_from_index(LATE_RECIPE_AT),
        recipe_index: 1,
        ..early.clone()
    };

    assert_eq!(
        body_recipe_prologue_end(&bytes, 0, RECORD_INDEX),
        Some(prologue_end)
    );
    assert_eq!(
        body_recipe_operand_end(&bytes, prologue_end, RECORD_INDEX, EARLY_RECIPE_AT),
        Some((RECORD_INDEX + 4, NEXT_AT))
    );
    assert_eq!(unique_body_recipe(&bytes, &header, &[&early]), Some(&early));
    assert_eq!(unique_body_recipe(&bytes, &header, &[&early, &late]), None);
}

/// The stream holds no record 104, so the header after the recipe closes the
/// member.
#[test]
fn a_recipe_with_a_further_item_closes_at_its_end_without_a_successor_record() {
    let mut bytes = Vec::new();
    for record_index in [100, 100, 101, 102, 103] {
        indexed_header(&mut bytes, *b"365", record_index);
    }
    let prologue_end = bytes.len();
    bytes.extend_from_slice(&[0; 10]);
    for word in [1_u32, 3, 1, 1] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    push_lp(&mut bytes, "1592");
    let item = [1_u32, 0, 0, 1, 9000, 0];
    for word in [11, 0, 0, 1].into_iter().chain(item).chain([16]) {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"body_recipe_data");
    bytes.extend_from_slice(&[0; 8]);
    let next_at = bytes.len();
    indexed_header(&mut bytes, *b"366", 2001);

    assert_eq!(
        body_recipe_operand_end(&bytes, prologue_end, 100, recipe_at),
        Some((2001, next_at))
    );
}

#[test]
fn legacy_cut_body_recipe_closes_at_its_profile_group() {
    use crate::design::decode::operands::body_recipes::{
        parse_body_recipe_operand_frame_with_index, unique_body_recipe_with_index, BodyRecipeFrame,
    };
    use cadmpeg_f3d_native::records::recipes::{
        ConstructionRecipeDesign, ConstructionRecipeSelector,
    };
    use cadmpeg_f3d_native::records::topology::body_recipe::DesignOperandOwner;

    let record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: "311".to_owned().try_into().unwrap(),
        record_index: 100,
    };
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"311", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    crate::test_support::push_marked_reference(&mut bytes, 102);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-1111-1111-1111-111111111111");
    lp_utf16(&mut bytes, "22222222-2222-2222-2222-222222222222");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    let serialization_at = bytes.len();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    indexed_header(&mut bytes, *b"262", 100);
    indexed_header(&mut bytes, *b"328", 101);
    indexed_header(&mut bytes, *b"301", 102);
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"body_recipe_data");
    bytes.extend_from_slice(&[0; 8]);
    let next_at = bytes.len();
    indexed_header(&mut bytes, *b"291", 103);
    let recipe = ConstructionRecipe {
        id: format!("f3d:Design/BulkStream.dat:construction-recipe#{recipe_at}"),
        byte_offset: u64_from_index(recipe_at),
        kind: ConstructionRecipeKind::Body,
        design: Some(ConstructionRecipeDesign {
            id: cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "291".into(),
                offset: u64_from_index(next_at + 4),
            },
            selector: Some(ConstructionRecipeSelector {
                value: 103,
                byte_offset: u64_from_index(next_at + 7),
            }),
        }),
        recipe_index: 0,
        record_index: None,
    };
    let recipes = [&recipe];
    let read = |bytes: &[u8], next_index| {
        let records = crate::design::test_support::indexed_record_offsets_for_test(bytes);
        let frame = BodyRecipeFrame::legacy_cut(bytes, &records, &record, next_index)?;
        let recipe = unique_body_recipe_with_index(bytes, &records, &record, frame, &recipes)?;
        parse_body_recipe_operand_frame_with_index(
            bytes,
            &records,
            90,
            DesignOperandOwner::Group {
                group_record_index: 98,
                group_member_ordinal: 0,
            },
            &record,
            recipe,
            frame,
        )
    };
    let operand = read(&bytes, 103).unwrap();
    assert_eq!(operand.nested_record_index(), 102);
    assert_eq!(operand.next_record_index(), 103);
    assert_eq!(operand.next_byte_offset(), u64_from_index(next_at));
    assert!(operand.references().is_empty());
    let wire = json::to_value(&operand).unwrap();
    let reloaded: cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand =
        json::from_value(wire).unwrap();
    assert_eq!(reloaded, operand);
    assert!(read(&bytes, 104).is_none());
    bytes[serialization_at] = 1;
    assert!(read(&bytes, 103).is_none());
}

#[test]
fn an_operand_keeps_the_links_before_the_last_entry_of_its_recipe() {
    use crate::design::decode::operands::body_recipes::{
        parse_body_recipe_operand_frame_with_index, BodyRecipeFrame,
    };
    use cadmpeg_f3d_native::records::topology::body_recipe::{
        DesignBodyLink, DesignBodyRecipeOperand, DesignOperandOwner,
    };

    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"367", 100);
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    crate::test_support::push_marked_reference(&mut bytes, 103);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    lp_utf16(&mut bytes, "11111111-1111-1111-1111-111111111111");
    lp_utf16(&mut bytes, "22222222-2222-2222-2222-222222222222");
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    indexed_header(&mut bytes, *b"264", 100);
    indexed_header(&mut bytes, *b"404", 101);
    indexed_header(&mut bytes, *b"416", 102);
    indexed_header(&mut bytes, *b"424", 103);
    bytes.extend_from_slice(&[0; 10]);
    for word in [1u32, 3, 1, 2] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for (identity, key) in [("1001", 7u32), ("1002", 8)] {
        push_lp(&mut bytes, identity);
        for word in [key, 0, 0] {
            bytes.extend_from_slice(&word.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&16u32.to_le_bytes());
    let recipe_at = bytes.len();
    bytes.extend_from_slice(b"body_recipe_data");
    bytes.extend_from_slice(&[0; 8]);
    indexed_header(&mut bytes, *b"280", 104);

    let record = DesignRecordHeader {
        id: "f3d:Design/BulkStream.dat:record#100".into(),
        byte_offset: 0,
        class_tag: "367".to_owned().try_into().unwrap(),
        record_index: 100,
    };
    let recipe = ConstructionRecipe {
        id: format!("f3d:Design/BulkStream.dat:construction-recipe#{recipe_at}"),
        byte_offset: u64_from_index(recipe_at),
        kind: ConstructionRecipeKind::Body,
        design: None,
        recipe_index: 0,
        record_index: None,
    };
    let operand = parse_body_recipe_operand_frame_with_index(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        90,
        DesignOperandOwner::Group {
            group_record_index: 98,
            group_member_ordinal: 0,
        },
        &record,
        &recipe,
        BodyRecipeFrame::Standard,
    )
    .unwrap();
    assert_eq!(
        operand.earlier_links,
        [DesignBodyLink {
            design_id: "1001".into(),
            design_reference: 7,
        }]
    );
    let wire = json::to_value(&operand).unwrap();
    let reloaded: DesignBodyRecipeOperand = json::from_value(wire).unwrap();
    assert_eq!(reloaded, operand);
}
