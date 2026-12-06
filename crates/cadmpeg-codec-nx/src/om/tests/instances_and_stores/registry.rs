// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_bytes::shifted_f64_bytes;
use crate::test_support::test_om::indexed_om_section;

use crate::om::color_tables;
use crate::om::indexed_sections;
use crate::om::tests::section_budget;
use crate::om::ExpressionUnit;

fn sample_color_table_bytes() -> Vec<u8> {
    let mut bytes = vec![0x02, 0x80, 0xd9, 0x01];
    for ordinal in 0..=216 {
        let name = if ordinal == 0 {
            "Background".to_string()
        } else {
            format!("Color {ordinal}")
        };
        bytes.push(u8::try_from(name.len() + 2).unwrap());
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    bytes.extend_from_slice(&[
        0x02, 0x14, 0xff, 0x06, 0x00, 0xf0, 0x02, 0x80, 0x9d, 0x80, 0xc7, 0x00, 0xc0, 0x13, 0x0a,
        0xc6, 0x01, 0x80, 0xd9, 0x80, 0xc8, 0x01, 0x01, 0x01,
    ]);
    for color_index in 1u16..=216 {
        bytes.push(0x05);
        if color_index < 128 {
            bytes.push(u8::try_from(color_index).expect("fixture value fits u8"));
        } else {
            bytes.extend_from_slice(&[
                0x80,
                u8::try_from(color_index - 1).expect("fixture value fits u8"),
            ]);
        }
        bytes.extend_from_slice(&[0x01, 0x80, 0xc8]);
        if color_index == 2 {
            bytes.extend_from_slice(&shifted_f64_bytes(2.0));
            let mut binary32 = 1.0_f32.to_be_bytes();
            binary32[0] += 0x10;
            bytes.extend_from_slice(&binary32);
            bytes.push(0x00);
        } else {
            bytes.extend_from_slice(&[0x01, 0x01, 0x01]);
        }
    }

    bytes
}

fn expression_declaration_name_for_test(
    bytes: &[u8],
) -> Option<crate::om::ExpressionDeclarationName<'_>> {
    crate::om::expression_declaration_name(bytes)
}

#[test]
fn om_color_table_requires_complete_names_indices_and_rgb_atoms() {
    let bytes = sample_color_table_bytes();

    let tables = color_tables(&bytes);
    assert_eq!(tables.len(), 1);
    assert_eq!(
        tables[0].background.map(|(component, _)| component.value()),
        [1.0, 1.0, 1.0]
    );
    assert_eq!(tables[0].definitions.len(), 216);
    assert_eq!(tables[0].definitions[0].name, "Color 1");
    assert_eq!(
        tables[0].definitions[0]
            .components
            .map(|(component, _)| component.value()),
        [1.0, 1.0, 1.0]
    );
    assert_eq!(
        tables[0].definitions[1]
            .components
            .map(|(component, _)| component.value()),
        [0.5, 0.25, 0.0]
    );
    let index_offset = tables[0].definitions[127].offset + 1;
    assert_eq!(bytes[index_offset..index_offset + 2], [0x80, 0x7f]);

    let mut wrong_background = bytes.clone();
    wrong_background[5] = b'b';
    assert!(color_tables(&wrong_background).is_empty());

    let mut malformed = bytes.clone();
    *malformed.last_mut().unwrap() = 0x02;
    assert!(color_tables(&malformed).is_empty());
    let truncated = &bytes[..bytes.len() - 1];
    assert!(color_tables(truncated).is_empty());
}

#[test]
fn om_registry_uses_length_framing_and_stays_outside_entity_payloads() {
    let mut bytes = indexed_om_section();
    bytes.extend_from_slice(b"\x10UGS::PayloadText");
    let sections = indexed_sections(&bytes, &section_budget());
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].types.len(), 1);
    assert_eq!(sections[0].types[0].name, "UGS::EXP_expression");
    assert_eq!(sections[0].types[0].registry_tail[0], 0x81);
    assert_eq!(sections[0].types[0].offset, 8);
}

#[test]
fn om_numeric_expression_retains_identity_name_unit_and_value() {
    let bytes = indexed_om_section();
    let section = indexed_sections(&bytes, &section_budget()).remove(0);
    let expression_records = section.numeric_expression_records();
    assert_eq!(expression_records[0].0, 1);
    let expressions = expression_records
        .iter()
        .map(|(_, expression)| expression)
        .collect::<Vec<_>>();
    assert_eq!(expressions.len(), 1);
    assert_eq!(expressions[0].object_id, Some(0x102));
    assert_eq!(
        expressions[0].name.as_str(),
        "p8_CircularPattern_pattern_Circular_Dir_offset_angle"
    );
    assert_eq!(expressions[0].name.index(), Some(8));
    assert_eq!(
        expressions[0].name.qualifier(),
        Some("CircularPattern_pattern_Circular_Dir_offset_angle")
    );
    assert_eq!(expressions[0].unit, ExpressionUnit::Degree);
    assert_eq!(expressions[0].expression, "120");
    assert_eq!(
        expressions[0]
            .constant_value()
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(120.0)
    );
    let declaration =
        expression_declaration_name_for_test(section.as_fixed().expect("fixed store")[1].bytes)
            .unwrap();
    assert_eq!(
        declaration.name.as_str(),
        "p8_CircularPattern_pattern_Circular_Dir_offset_angle"
    );
    assert_eq!(declaration.name.index(), 8);
    assert_eq!(
        declaration.name.qualifier(),
        Some("CircularPattern_pattern_Circular_Dir_offset_angle")
    );
    assert_eq!(declaration.literal, Some("120"));
    let declaration =
        expression_declaration_name_for_test(b"\x04\x04p1\0\x04\x0a-5.1 * 2\0").unwrap();
    assert_eq!(declaration.name.as_str(), "p1");
    assert_eq!(declaration.literal, Some("-5.1 * 2"));
    let declaration =
        expression_declaration_name_for_test(b"\x04\x04p1\0\x04\x055.1\0\x04\x05120\0").unwrap();
    assert_eq!(declaration.literal, None);
    assert!(expression_declaration_name_for_test(b"\x04\x04p1\0\x04\x04p2\0").is_none());
    assert!(expression_declaration_name_for_test(b"\x04\x05p1-\0").is_none());
}

#[test]
fn declaration_scalar_lane_reads_the_first_value_and_rejects_ambiguous_frames() {
    let wide = |value: f64| {
        let mut raw = (value * 4.0).to_be_bytes();
        raw[0] -= 0x10;
        raw
    };
    let mut record = b"\x04\x04p1\0\x02\x03\x82\xcc\x01\x02".to_vec();
    record.extend(wide(12.5));
    record.extend(wide(20.0));
    record.extend(wide(-4.0));
    record.extend([0xf0, 0]);
    assert_eq!(
        expression_declaration_name_for_test(&record)
            .unwrap()
            .cached_value
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(12.5)
    );
    let lane = record[5..].to_vec();
    record.extend(lane);
    assert_eq!(
        expression_declaration_name_for_test(&record)
            .unwrap()
            .cached_value,
        None
    );
    record.truncate(7);
    assert_eq!(
        expression_declaration_name_for_test(&record)
            .unwrap()
            .cached_value,
        None
    );
}

#[test]
fn declaration_single_scalar_lanes_read_their_value() {
    for prefix in [
        &[0x02, 0x03, 0x01, 0x0c][..],
        &[0x02, 0x03, 0x82, 0xc8, 0x01][..],
        &[0x02, 0x01, 0x82, 0xc8, 0x01][..],
        &[0x02, 0x03, 0x82, 0xcc, 0x01][..],
        &[0x22, 0x01, 0x82, 0xc8, 0x01][..],
    ] {
        let mut record = b"\x04\x04p1\0".to_vec();
        record.extend(prefix);
        let mut raw = (5.5_f64 * 4.0).to_be_bytes();
        raw[0] -= 0x10;
        record.extend(raw);
        record.extend([0xf0, 0]);
        assert_eq!(
            expression_declaration_name_for_test(&record)
                .unwrap()
                .cached_value
                .map(cadmpeg_ir::scalar::FiniteReal::get),
            Some(5.5)
        );
    }
}

#[test]
fn unindexed_expression_cache_requires_the_complete_declaration_frame() {
    let mut record = b"\x04\x04p2\0\x04\x0611/2\0\xff\0\x0b".to_vec();
    record.extend([0; 10]);
    record.extend([0x11, 0x18, 0x02, 0x03, 0x82, 0xc8, 0x01]);
    let mut raw = (5.5_f64 * 4.0).to_be_bytes();
    raw[0] -= 0x10;
    record.extend(raw);
    record.extend([0xf0, 0, 0x1f, 0x1f]);
    let found = crate::om::unindexed_expression_caches(&record);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].name, found[0].formula, found[0].value.get()),
        ("p2", Some("11/2"), 5.5)
    );
    record.pop();
    assert!(crate::om::unindexed_expression_caches(&record).is_empty());

    let mut indexed_text = b"\x04\x04p2\0\x06\x0d\xff\0\x0b".to_vec();
    indexed_text.extend([0; 10]);
    indexed_text.extend([0x11, 0x18, 0x02, 0x03, 0x82, 0xc8, 0x01]);
    indexed_text.extend(raw);
    indexed_text.extend([0xf0, 0, 0x1f, 0x1f]);
    let found = crate::om::unindexed_expression_caches(&indexed_text);
    assert_eq!(
        (found[0].name, found[0].formula, found[0].value.get()),
        ("p2", None, 5.5)
    );
    indexed_text.truncate(indexed_text.len() - 2);
    indexed_text.extend([0x81, 0x7b, 0x81, 0x7b]);
    assert_eq!(
        crate::om::unindexed_expression_caches(&indexed_text).len(),
        1
    );
    let index_at = indexed_text.iter().position(|byte| *byte == 0x11).unwrap();
    indexed_text.splice(index_at..index_at + 2, [0x80, 0x90, 0x82, 0xf9]);
    assert_eq!(
        crate::om::unindexed_expression_caches(&indexed_text).len(),
        1
    );

    let mut dependent = b"\x04\x04p2\0\x04\x04p1\0\xff\x01\x02\x4d\x0a".to_vec();
    dependent.extend([0; 10]);
    dependent.extend([0x11, 0xa0, 0x19, 0xca, 0x02, 0x03, 0x82, 0xc8, 0x01]);
    dependent.extend(raw);
    dependent.extend([0xf0, 0, 0x1f, 0x1f]);
    let found = crate::om::unindexed_expression_caches(&dependent);
    assert_eq!(
        (found[0].name, found[0].formula, found[0].value.get()),
        ("p2", Some("p1"), 5.5)
    );
}

#[test]
fn three_value_declaration_accepts_an_exact_two_secondary_slot() {
    let mut record = b"\x04\x04p1\0\x02\x03\x82\xc8\x01\x03".to_vec();
    let mut raw = (3.5_f64 * 4.0).to_be_bytes();
    raw[0] -= 0x10;
    record.extend(raw);
    record.extend(raw);
    record.extend([2, 0xf0, 0]);
    assert_eq!(
        expression_declaration_name_for_test(&record)
            .unwrap()
            .cached_value
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(3.5)
    );
}

#[test]
fn declaration_single_scalar_can_state_exact_two() {
    let record = b"\x04\x04p1\0\x02\x03\x82\xcc\x01\x02\xf0\0";
    assert_eq!(
        expression_declaration_name_for_test(record)
            .unwrap()
            .cached_value
            .map(cadmpeg_ir::scalar::FiniteReal::get),
        Some(2.0)
    );
}
