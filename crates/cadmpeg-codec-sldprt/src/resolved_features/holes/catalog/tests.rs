// SPDX-License-Identifier: Apache-2.0

use super::{read, EndCondition, Family, Field, HoleData};
use cadmpeg_core::text::NonBlankString;

fn text(bytes: &mut Vec<u8>, value: &str) {
    let units = u8::try_from(value.encode_utf16().count()).expect("short test string");
    bytes.extend([0xff, 0xfe, 0xff, units]);
    for unit in value.encode_utf16() {
        bytes.extend(unit.to_le_bytes());
    }
}

fn header(bytes: &mut Vec<u8>, end: u32, depth: f64) {
    bytes.extend(end.to_le_bytes());
    bytes.extend(0u16.to_le_bytes());
    bytes.extend(depth.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
}

fn data(names: [&str; 2], words: [u32; 2], end: u32, designation: [&str; 3]) -> Vec<u8> {
    let mut bytes = vec![0; 8];
    header(&mut bytes, end, 0.012);
    for name in names {
        text(&mut bytes, name);
    }
    for value in [words[0], words[1], 0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in designation {
        text(&mut bytes, value);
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
    assert_eq!(value.family, Field::Stated(Family::Tapped));
    let unnamed_type = data(
        ["Étiquette A", "Étiquette B"],
        [260, 1],
        2,
        ["ISO", "Socket head cap screw", "M8"],
    );
    let value = read(&unnamed_type);
    assert_eq!(value.end, Field::Stated(EndCondition::UpToNext));
    assert_eq!(value.family, Field::Stated(Family::Counterbore));
    assert_eq!(value.designation.value().unwrap().size, Some(size("M8")));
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
