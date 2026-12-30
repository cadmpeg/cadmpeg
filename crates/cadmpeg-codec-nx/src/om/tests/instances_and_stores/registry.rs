// SPDX-License-Identifier: Apache-2.0

use crate::test_support::test_bytes::with_byte;
use crate::test_support::test_om::{color_table, indexed_om_section, ColorNames};

use crate::om::color_tables;
use crate::om::indexed_sections;
use crate::om::tests::section_budget;
use crate::om::ExpressionUnit;

fn expression_declaration_name_for_test(
    bytes: &[u8],
) -> Option<crate::om::ExpressionDeclarationName<'_>> {
    crate::om::expression_declaration_name(bytes)
}

#[test]
fn a_color_table_states_its_names_in_a_roster_or_in_its_entries() {
    for names in [ColorNames::Roster, ColorNames::Entries] {
        for class in [&[0x80, 0xc8][..], &[0x81, 0x2e], &[0x7f]] {
            let bytes = color_table(class, names);
            let tables = color_tables(&bytes);
            let [table] = tables.as_slice() else {
                panic!("one color table");
            };
            assert_eq!(
                table.background.map(|(component, _)| component.value()),
                [1.0; 3]
            );
            assert_eq!(table.definitions.len(), 216);
            assert_eq!(table.definitions[0].name, "Color 1");
            assert_eq!(table.definitions[215].name, "Color 216");
            let rgb = |index: usize| {
                table.definitions[index - 1]
                    .components
                    .map(|(component, _)| component.value())
            };
            assert_eq!(rgb(1), [1.0; 3]);
            assert_eq!(rgb(2), [0.5, 0.25, 0.0]);
            for definition in &table.definitions {
                assert!(bytes[definition.offset..].starts_with(class));
            }
        }
    }
}

#[test]
fn corpus_palettes_hold_their_named_colors() {
    for (bytes, steel) in [
        (
            &include_bytes!("../../../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt")
                [..],
            [152.0, 170.0, 175.0],
        ),
        (
            &include_bytes!("../../../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt")[..],
            [156.0, 168.0, 171.0],
        ),
    ] {
        let tables = color_tables(bytes);
        let [table] = tables.as_slice() else {
            panic!("one color table");
        };
        for (index, name, levels) in [
            (44, "Light Gray", [204.0; 3]),
            (87, "Silver Gray", [153.0; 3]),
            (129, "Medium Steel", steel),
            (130, "Granite Gray", [102.0; 3]),
        ] {
            let definition = &table.definitions[index - 1];
            assert_eq!(definition.name, name);
            for ((component, _), level) in definition.components.iter().zip(levels) {
                assert!((component.value() * 255.0 - level).abs() < 2e-5, "{name}");
            }
        }
    }
}

#[test]
fn a_color_table_that_leaves_its_grammar_is_refused() {
    let background = |bytes: &[u8]| {
        memchr::memmem::find(bytes, b"Background").expect("the background has a name")
    };
    for names in [ColorNames::Roster, ColorNames::Entries] {
        let bytes = color_table(&[0x80, 0xc8], names);
        assert!(color_tables(&with_byte(&bytes, background(&bytes), b'b')).is_empty());
        assert!(color_tables(&bytes[..bytes.len() - 1]).is_empty());
        // The last entry names another class.
        let last = memchr::memmem::rfind(&bytes, &[0x80, 0xc8]).expect("an entry class");
        assert!(color_tables(&with_byte(&bytes, last + 1, 0xc9)).is_empty());
    }
    let roster = color_table(&[0x80, 0xc8], ColorNames::Roster);
    // The last entry names the roster entry of another ordinal.
    assert!(color_tables(&with_byte(&roster, roster.len() - 2, 0xd7)).is_empty());
    // No roster comes before the entries.
    assert!(color_tables(&with_byte(&roster, 0, 0x03)).is_empty());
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
