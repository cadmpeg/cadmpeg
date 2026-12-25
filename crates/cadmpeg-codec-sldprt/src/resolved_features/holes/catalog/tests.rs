// SPDX-License-Identifier: Apache-2.0

use super::{read, EndCondition, Family, Field, HoleData, TypeEnd};
use crate::test_support::put_cstring;
use cadmpeg_core::text::NonBlankString;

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

/// The parameter names, control words and designation after a header.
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

fn size(value: &str) -> cadmpeg_ir::design::dimension::Dimension<NonBlankString> {
    cadmpeg_ir::design::dimension::Dimension::Literal(
        NonBlankString::new(value.to_owned()).unwrap(),
    )
}

#[test]
fn catalogue_fields_keep_their_designations() {
    let bytes = data(
        ["Hole Dia.", "Hole Depth"],
        [220, 0],
        0,
        ["ANSI Metric", "Drill sizes", "6.0"],
    );
    let value = read(&bytes);
    let designation = value.designation.value().unwrap();
    assert_eq!(designation.standard.as_str(), "ANSI Metric");
    assert_eq!(designation.kind.unwrap().as_str(), "Drill sizes");
    assert_eq!(designation.size, Some(size("6.0")));
    assert_eq!(value.end, Field::Stated(EndCondition::Blind));
    assert_eq!(value.type_end, Field::Stated(TypeEnd::Stops));
    assert_eq!(value.family, Field::Stated(Family::Drilled));
    for end in 0..bytes.len() {
        assert_eq!(read(&bytes[..end]), HoleData::UNSTATED);
    }
}

#[test]
fn any_parameter_names_frame_the_record() {
    let tapped = data(
        ["Label A", "Label B"],
        [254, 3],
        1,
        ["ISO", "Tapped hole", "M6x1.0"],
    );
    let value = read(&tapped);
    assert_eq!(value.end, Field::Stated(EndCondition::ThroughAll));
    assert_eq!(value.type_end, Field::Stated(TypeEnd::Through));
    assert_eq!(value.family, Field::Stated(Family::Tapped));
    let unnamed_type = data(
        ["Étiquette A", "Étiquette B"],
        [260, 1],
        2,
        ["ISO", "Socket head cap screw", "M8"],
    );
    let value = read(&unnamed_type);
    assert_eq!(value.end, Field::Stated(EndCondition::UpToNext));
    assert_eq!(value.type_end, Field::Unstated);
    assert_eq!(value.family, Field::Stated(Family::Counterbore));
    assert_eq!(value.designation.value().unwrap().size, Some(size("M8")));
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
    // A blind and a through record of one through type.
    let merged = record([210, 0], 0).merge(record([210, 0], 1)).checked();
    assert_eq!(merged.end, Field::Conflicting);
    // A through record of an unlisted type and a second form that stops.
    let merged = record([260, 0], 1)
        .merge(read(&second_form([243, 3], 0, true)))
        .checked();
    assert_eq!(merged.end, Field::Conflicting);
    assert_eq!(merged.type_end, Field::Stated(TypeEnd::Stops));
}

#[test]
fn slot_families_type_a_slot() {
    for (words, family) in [
        ([230, 9], Family::Slot),
        ([220, 9], Family::Slot),
        ([210, 7], Family::CounterboreSlot),
    ] {
        let value = read(&data(
            ["Label A", "Label B"],
            words,
            0,
            ["GB", "Kind A", "M3"],
        ));
        assert_eq!(value.family, Field::Stated(family));
        assert!(family.is_slot());
    }
    assert!(!Family::Counterbore.is_slot());
}

#[test]
fn an_unstated_end_condition_and_a_blank_standard_stay_unread() {
    let mut bytes = data(["Dia.", "Depth"], [0, 5], 1, ["", "", ""]);
    bytes[8..12].copy_from_slice(&0x0426_0000u32.to_le_bytes());
    assert_eq!(read(&bytes), HoleData::UNSTATED);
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

/// A record of the second data form whose identifier bytes read as end
/// condition `end` where the data header stands.
fn second_form(words: [u32; 2], end: u16, prefix: bool) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    for value in [-1.0f64, 1.0, 1.0, -1.0] {
        let value = if prefix { value } else { 0.0 };
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0u32.to_le_bytes());
    bytes.extend((u32::from(end) << 16).to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(0.0f64.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    body(bytes, ["Label A", "Label B"], words, ["ISO", "Drill", "6"])
}

#[test]
fn the_second_data_form_states_no_end_condition_but_its_hole_type() {
    let value = read(&second_form([220, 0], 1, true));
    assert_eq!(value.end, Field::Unstated);
    assert_eq!(value.type_end, Field::Stated(TypeEnd::Stops));
    assert_eq!(value.family, Field::Stated(Family::Drilled));
    let value = read(&second_form([230, 0], 2, true));
    assert_eq!(value.end, Field::Unstated);
    assert_eq!(value.type_end, Field::Stated(TypeEnd::Through));
    let header = read(&second_form([220, 0], 1, false));
    assert_eq!(header.end, Field::Stated(EndCondition::ThroughAll));
}

#[test]
fn a_complete_record_states_what_its_leading_fields_state() {
    let designation = ["ANSI Metric", "Drill sizes", "6.0"];
    let mut bytes = data(["Label A", "Label B"], [243, 3], 0, designation);
    let leading = read(&bytes);
    for value in [0.006f64, 0.012, 0.0, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    put_cstring(&mut bytes, "Label C");
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    put_cstring(&mut bytes, "Description");
    put_cstring(&mut bytes, "");
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    put_cstring(&mut bytes, "Label D");
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes.extend(0.006f64.to_le_bytes());
    bytes.extend([0; 52]);
    put_cstring(&mut bytes, "Label E");
    bytes.extend([0; 12]);
    for value in [1u32, 1, u32::MAX, 0, 0] {
        bytes.extend(value.to_le_bytes());
    }
    put_cstring(&mut bytes, "");
    put_cstring(&mut bytes, "");
    bytes.extend([0; 32]);
    assert_eq!(read(&bytes), leading);
    assert_eq!(leading.end, Field::Stated(EndCondition::Blind));
    assert_eq!(leading.type_end, Field::Stated(TypeEnd::Stops));
    assert_eq!(leading.family, Field::Stated(Family::Tapped));
    assert_eq!(
        leading.designation.value().unwrap().standard.as_str(),
        "ANSI Metric"
    );
}

/// The third control word is `0` or `3`, and the record states its fields with either.
#[test]
fn a_record_with_the_third_control_word_three_states_its_fields() {
    let with = |third: u32| {
        let mut bytes = vec![0; 8];
        header(&mut bytes, 0, 0.012);
        put_cstring(&mut bytes, "Hole Dia.");
        put_cstring(&mut bytes, "Hole Depth");
        for word in [200, 1, third] {
            bytes.extend(word.to_le_bytes());
        }
        for value in ["ANSI Inch", "Binding Head Screw", "#00"] {
            put_cstring(&mut bytes, value);
        }
        read(&bytes)
    };
    assert_eq!(with(3), with(0));
    assert_eq!(with(3).end, Field::Stated(EndCondition::Blind));
    assert_eq!(with(3).designation.value().unwrap().size, Some(size("#00")));
    assert_eq!(with(7), HoleData::UNSTATED);
}
