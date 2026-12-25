// SPDX-License-Identifier: Apache-2.0

use super::{read, EndCondition, Family, Field, HoleData, TypeEnd};
use crate::test_support::put_cstring;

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
