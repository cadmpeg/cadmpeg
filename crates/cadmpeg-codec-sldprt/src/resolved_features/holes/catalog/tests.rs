// SPDX-License-Identifier: Apache-2.0

use super::{read, EndCondition, Family, Field, HoleData, TypeEnd};
use crate::test_support::put_cstring;
use cadmpeg_test_support::bytes::push_fields;

fn header(bytes: &mut Vec<u8>, end: u32, depth: f64) {
    bytes.extend(end.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(depth.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
}

fn data(names: [&str; 2], words: [u32; 2], end: u32, designation: [&str; 3]) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    header(&mut bytes, end, 0.012);
    body(bytes, names, words, designation)
}

fn body(mut bytes: Vec<u8>, names: [&str; 2], words: [u32; 2], designation: [&str; 3]) -> Vec<u8> {
    for name in names {
        put_cstring(&mut bytes, name);
    }
    for value in [words[0], words[1], 0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in designation {
        put_cstring(&mut bytes, value);
    }
    bytes
}

#[test]
fn an_end_condition_against_the_hole_type_stays_unread() {
    let record = |words, end| {
        read(&data(
            ["Label A", "Label B"],
            words,
            end,
            ["GB", "Kind A", "M3"],
        ))
    };
    let value = record([220, 0], 1).checked();
    assert_eq!(value.end, Field::Conflicting);
    assert_eq!(value.type_end, Field::Stated(TypeEnd::Stops));
    assert_eq!(record([230, 0], 0).checked().end, Field::Conflicting);
    assert_eq!(
        record([230, 0], 2).checked().end,
        Field::Stated(EndCondition::UpToNext)
    );
    let merged = record([210, 0], 0).merge(record([210, 0], 1)).checked();
    assert_eq!(merged.end, Field::Conflicting);
    let merged = record([260, 0], 1)
        .merge(read(&second_form([243, 3], 0, true)))
        .checked();
    assert_eq!(merged.end, Field::Conflicting);
    assert_eq!(merged.type_end, Field::Stated(TypeEnd::Stops));
}

#[test]
fn records_that_disagree_on_one_field_keep_the_fields_they_agree_on() {
    let record =
        |designation: [&str; 3]| data(["Hole Dia.", "Hole Depth"], [220, 0], 0, designation);
    let mut bytes = record(["ANSI Metric", "Drill sizes", "6.0"]);
    bytes.extend(record(["ANSI Metric", "Drill sizes", "8.0"]));
    let value = read(&bytes);
    assert_eq!(value.end, Field::Stated(EndCondition::Blind));
    assert_eq!(value.family, Field::Stated(Family::Drilled));
    assert_eq!(value.designation, Field::Conflicting);
}

#[test]
fn a_conflict_outlasts_a_later_agreeing_or_unstated_record() {
    let blind = read(&data(["A", "B"], [220, 0], 0, ["ISO", "Drill", "6"]));
    let through = read(&data(["A", "B"], [220, 0], 1, ["ISO", "Drill", "6"]));
    let merged = blind
        .clone()
        .merge(through)
        .merge(blind.clone())
        .merge(HoleData::UNSTATED);
    assert_eq!(merged.end, Field::Conflicting);
    assert_eq!(merged.family, Field::Stated(Family::Drilled));
    assert_eq!(HoleData::UNSTATED.merge(blind.clone()), blind);
    assert_eq!(merged.designation, blind.designation);
}

fn second_form(words: [u32; 2], end: u16, prefix: bool) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    for value in [-1.0f64, 1.0, 1.0, -1.0] {
        let value = if prefix { value } else { 0.0 };
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((u32::from(end) << 16).to_le_bytes());
    push_fields(&mut bytes, "u32:0 f64:0.0 u32:1");
    body(bytes, ["Label A", "Label B"], words, ["ISO", "Drill", "6"])
}

#[test]
fn a_designation_without_a_standard_name_stays_stated() {
    let value = read(&data(
        ["Hole Dia.", "Hole Depth"],
        [220, 0],
        0,
        ["", "Socket Head", "M4"],
    ));
    assert_eq!(value.designation, Field::Unstated);
    assert_ne!(value.unplaced, Field::Unstated);
}

#[test]
fn a_designation_with_a_standard_wins_over_one_without() {
    let record = |designation| data(["Hole Dia.", "Hole Depth"], [220, 0], 0, designation);
    let named = read(&record(["ISO", "Socket Head", "M4"]));
    let nameless = read(&record(["", "Socket Head", "M4"]));
    for merged in [
        named.clone().merge(nameless.clone()),
        nameless.merge(named.clone()),
    ] {
        assert_eq!(merged.designation, named.designation);
    }
}

#[test]
fn a_size_that_names_no_standard_keeps_its_other_parts() {
    let (size, [kind, designation, _]) =
        super::standard_size(["", "Tapped hole", "M6"].map(str::to_owned));
    assert!(size.is_none());
    assert_eq!(kind, cadmpeg_core::text::NonBlankString::new("Tapped hole"));
    assert_eq!(designation, cadmpeg_core::text::NonBlankString::new("M6"));
}
