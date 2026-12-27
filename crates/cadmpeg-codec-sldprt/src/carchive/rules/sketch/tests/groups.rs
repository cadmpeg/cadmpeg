// SPDX-License-Identifier: Apache-2.0
//! The entries of a relation group and the relations that bind its members.

use crate::carchive::reader::{Ptr, Reader, V};
use crate::carchive::reader::{WalkedEntry, WalkedForm, WalkedOffset, WalkedRow};
use crate::carchive::rules::sketch::{core, linpatt, offset_dimension, polygon, slot, Rel};
use crate::test_support::carchive::read_with_classes;

const LINE: u16 = 0x8001;
const POINT: u16 = 0x8002;
const PLACEHOLDER: u16 = 0x777f;
const VERSION: u32 = 12_000;

fn read<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    let known = [(1, "sgLineHandle"), (2, "sgPointHandle")];
    let known = known.map(|(index, class)| (index, class.into()));
    read_with_classes(bytes, known.into(), 3, Some(VERSION), read)
}

/// A handle of class `tag`; the placeholder ends with a u32 `0`.
fn handle(tag: u16, slot: Option<u16>) -> Vec<u8> {
    let mut bytes = tag.to_le_bytes().to_vec();
    bytes.extend_from_slice(&slot.unwrap_or(PLACEHOLDER).to_le_bytes());
    let minus = if slot.is_some() { -1_i32 } else { -2 };
    bytes.extend_from_slice(&minus.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    if slot.is_none() {
        bytes.extend_from_slice(&[0; 4]);
    }
    bytes
}

fn words(words: &[u16]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[test]
fn a_polygon_entry_names_its_ordinal_and_its_center() {
    let mut bytes = words(&[5, 0, 6, 0, 0, 0, 0, 2, 0, 6, 6]);
    bytes.extend_from_slice(&[0; 24]);
    bytes.extend(handle(LINE, None));
    bytes.extend(handle(LINE, None));
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend(handle(LINE, Some(4)));
    bytes.extend_from_slice(&[1, 0, 1, 0]);
    bytes.extend(handle(POINT, Some(3)));
    bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    let entry_read = read(&bytes, |reader| polygon(reader, 6));
    let form = WalkedForm::Polygon {
        ordinal: 2,
        sides: 6,
        circle: Some(4),
        center: Some(3),
        at: [0.0; 2],
    };
    let entry = WalkedEntry {
        id: Some(5),
        count: None,
        form,
    };
    assert_eq!(entry_read.ok(), Some((6, Rel::Group(entry))));
}

#[test]
fn a_linear_entry_names_the_entries_and_the_counts_of_its_directions() {
    let mut bytes = words(&[12, 0, 14, 0, 0, 0, 0, 2, 7, 2, 7, 0, 1]);
    for value in [0.6_f64, 0.8, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend(handle(LINE, Some(9)));
    bytes.extend(handle(LINE, None));
    bytes.extend_from_slice(&[1, 0]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0, 0]);
    bytes.extend_from_slice(&0.25_f64.to_le_bytes());
    bytes.extend_from_slice(&[1, 0]);
    let entry_read = read(&bytes, |reader| linpatt(reader, 5));
    let form = WalkedForm::Linear {
        ordinals: [0, 1],
        instances: [2, 7],
        direction: [0.6, 0.8],
        line: Some(9),
        pitch: 0.25,
    };
    let entry = WalkedEntry {
        id: Some(12),
        count: None,
        form,
    };
    assert_eq!(entry_read.ok(), Some((5, Rel::Group(entry))));
}

#[test]
fn a_relation_names_its_type_its_operands_and_its_last_word() {
    let mut bytes = vec![0; 8];
    bytes.extend_from_slice(&[0xff; 4]);
    bytes.extend_from_slice(&[0; 16]);
    let at = bytes.len();
    bytes.extend(words(&[47, 0, 2, 0, 0, 3, 0]));
    let cells = bytes.len();
    bytes.extend(handle(LINE, Some(1)));
    bytes.extend(handle(LINE, Some(8)));
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0xff; 8]);
    bytes.extend_from_slice(&[0; 24]);
    let row = read(&bytes, |reader| core(reader, 2));
    let operand = |slot| ("sgLineHandle".to_owned(), Some(slot));
    assert_eq!(
        row.ok(),
        Some(WalkedRow {
            at,
            cells,
            place: None,
            applied: true,
            index: 3,
            operands: vec![operand(1), operand(8)],
        })
    );
    // The word after the operand count is the flag of the row.
    let mut flagged = bytes.clone();
    flagged[at + 6] = 1;
    let row = read(&flagged, |reader| core(reader, 2));
    assert_eq!(row.ok().map(|row| row.applied), Some(false));
}

#[test]
fn an_offset_dimension_names_what_it_sizes() {
    let object = |class: &str, value: V| Ptr::Obj {
        class: class.into(),
        value,
    };
    let parameter = V::map([
        ("name", V::Str("D4".to_owned())),
        ("ops", V::List(vec![V::Int(7), V::Int(1)])),
        ("role", V::Int(2)),
    ]);
    let dimension = |class: &str| {
        let parameter = object("moLengthParameter_c", parameter.clone());
        offset_dimension(&object(class, V::from(parameter)))
    };
    let offset = |sketch| {
        Some(WalkedOffset {
            name: "D4".to_owned(),
            sketch,
            applied: true,
            operand: Some(7),
        })
    };
    assert_eq!(dimension("sgOffsetDim"), offset(false));
    assert_eq!(dimension("sgSkOffsetDim"), offset(true));
    assert_eq!(dimension("sgPntPntDist"), None);
}

#[test]
fn a_slot_keeps_where_its_record_head_stands() {
    let mut bytes = words(&[1, 0, 2, 0]);
    bytes.extend_from_slice(&[0; 72]);
    for index in 0..6 {
        bytes.extend(handle(if index < 4 { LINE } else { POINT }, Some(index)));
    }
    let slots = read(&bytes, |reader| slot(reader).map(|_| reader.slots.clone()));
    assert_eq!(slots.ok(), Some(vec![8]));
}
