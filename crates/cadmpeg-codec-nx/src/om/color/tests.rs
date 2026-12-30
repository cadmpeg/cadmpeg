// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the NX color table parser, including forward and reversed
//! name rosters and strict rejection of malformed tables.

use super::{color_tables, PALETTE_SIZE};
use crate::test_support::test_bytes::with_byte;
use crate::test_support::test_om::{color_table, ColorNames};

#[test]
fn color_tables_accept_inline_forward_and_reversed_rosters() {
    for names in [
        ColorNames::Entries,
        ColorNames::Roster,
        ColorNames::ReversedRoster,
    ] {
        for class in [&[0x80, 0xc8][..], &[0x81, 0x2e], &[0x7f]] {
            let bytes = color_table(class, names);
            let tables = color_tables(&bytes);
            let [table] = tables.as_slice() else {
                panic!("expected one color table");
            };
            assert_eq!(
                table.background.map(|(component, _)| component.value()),
                [1.0; 3]
            );
            assert_eq!(table.definitions.len(), PALETTE_SIZE);
            assert_eq!(table.definitions[0].name, "Color 1");
            assert_eq!(table.definitions[1].name, "Color 2");
            assert_eq!(table.definitions[PALETTE_SIZE - 1].name, "Color 216");
            assert_eq!(
                table.definitions[0]
                    .components
                    .map(|(component, _)| component.value()),
                [1.0; 3]
            );
            assert_eq!(
                table.definitions[1]
                    .components
                    .map(|(component, _)| component.value()),
                [0.5, 0.25, 0.0]
            );
            for definition in &table.definitions {
                assert!(bytes[definition.offset..].starts_with(class));
            }
        }
    }
}

#[test]
fn color_tables_reject_corrupted_or_mixed_rosters() {
    let background = |bytes: &[u8]| {
        memchr::memmem::find(bytes, b"Background").expect("the background has a name")
    };
    for names in [
        ColorNames::Entries,
        ColorNames::Roster,
        ColorNames::ReversedRoster,
    ] {
        let bytes = color_table(&[0x80, 0xc8], names);
        assert!(color_tables(&with_byte(&bytes, background(&bytes), b'b')).is_empty());
        assert!(color_tables(&bytes[..bytes.len() - 1]).is_empty());
        let last = memchr::memmem::rfind(&bytes, &[0x80, 0xc8]).expect("an entry class");
        assert!(color_tables(&with_byte(&bytes, last + 1, 0xc9)).is_empty());
    }
    let forward = color_table(&[0x80, 0xc8], ColorNames::Roster);
    assert!(color_tables(&with_byte(&forward, forward.len() - 2, 0xd7)).is_empty());
    assert!(color_tables(&with_byte(&forward, 0, 0x03)).is_empty());

    let reversed = color_table(&[0x80, 0xc8], ColorNames::ReversedRoster);
    // Last entry must reference roster index 0 (token `01`), not `02`.
    assert!(color_tables(&with_byte(&reversed, reversed.len() - 2, 0x02)).is_empty());
    // No roster before entries.
    assert!(color_tables(&with_byte(&reversed, 0, 0x03)).is_empty());
    // First entry referencing neither 0 nor 216 is rejected.
    let first_ref = memchr::memmem::find(&reversed, &[0x05, 0x80, 0xd8]).expect("first ref");
    assert!(color_tables(&with_byte(&reversed, first_ref + 2, 0xd7)).is_empty());
    // Second entry breaking the descending sequence (216 -> 215) is rejected.
    let second_ref = memchr::memmem::find(&reversed, &[0x05, 0x80, 0xd7]).expect("second ref");
    assert!(color_tables(&with_byte(&reversed, second_ref + 2, 0xd6)).is_empty());
}

#[test]
fn color_tables_reject_mixed_inline_and_roster_entries() {
    let mut bytes = color_table(&[0x80, 0xc8], ColorNames::ReversedRoster);
    // Replace entry 1's roster reference `05 80 d7` with an inline name `03 09 Color 1\0`.
    let second_ref = memchr::memmem::find(&bytes, &[0x05, 0x80, 0xd7]).expect("second ref");
    bytes.splice(
        second_ref..second_ref + 3,
        [0x03, 0x09, b'C', b'o', b'l', b'o', b'r', b' ', b'1', 0x00],
    );
    assert!(color_tables(&bytes).is_empty());
}

#[test]
fn color_tables_decode_public_nx_palettes() {
    for (bytes, steel) in [
        (
            &include_bytes!("../../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt")[..],
            [152.0, 170.0, 175.0],
        ),
        (
            &include_bytes!("../../../../../corpus/nist-pmi/nx/NIST mtc crada assembly.prt")[..],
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
