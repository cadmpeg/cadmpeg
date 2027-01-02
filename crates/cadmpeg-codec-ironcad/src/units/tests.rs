// SPDX-License-Identifier: Apache-2.0

use crate::test_support::name;
use cadmpeg_ir::design::units::UnitSymbol;

use super::scene_units;

fn entry(scale: f64, unit: &str, abbreviation: &str) -> Vec<u8> {
    [
        vec![0, 0],
        scale.to_le_bytes().to_vec(),
        name(unit),
        name(abbreviation),
        name("2,5"),
    ]
    .concat()
}

fn document(length: Vec<u8>) -> Vec<u8> {
    [
        name("scene.ics"),
        length,
        entry(std::f64::consts::PI / 180.0, "Degrees", "deg"),
        entry(1.0, "Centimeters", "cm"),
        entry(1.0, "Kilograms", "kg"),
    ]
    .concat()
}

#[test]
fn a_listed_name_selects_the_unit_and_a_contradicting_scale_is_noted() {
    let scene = scene_units(&document(entry(0.0254, "Millimeters", "mm"))).unwrap();
    assert_eq!(scene.units.unwrap().length, UnitSymbol::Mm);
    assert_eq!(scene.conflicts.len(), 1);
    assert!(scene.unrecognized.is_empty());
}

#[test]
fn an_unlisted_length_name_is_selected_by_its_si_scale() {
    let scene = scene_units(&document(entry(0.001, "Millimetres", "mm"))).unwrap();
    assert_eq!(scene.units.unwrap().length, UnitSymbol::Mm);
    assert_eq!(scene.unrecognized.len(), 1);
}

#[test]
fn an_unlisted_length_entry_never_takes_the_second_length_entry() {
    let scene = scene_units(&document(entry(0.1, "Decimeters", "dm"))).unwrap();
    assert!(scene.units.is_none());
    assert_eq!(scene.unrecognized.len(), 1);
}

fn legacy_entry(scale: f64, unit: &str, abbrev: &str, precision: &str) -> Vec<u8> {
    let mut out = scale.to_le_bytes().to_vec();
    for text in [unit, abbrev, precision] {
        out.push(u8::try_from(text.len()).unwrap());
        out.extend_from_slice(text.as_bytes());
    }
    out
}

fn legacy_document(version: u32, length: &[u8]) -> Vec<u8> {
    let mut out = version.to_le_bytes().to_vec();
    out.resize(48, 0);
    out.extend_from_slice(length);
    out.extend_from_slice(&legacy_entry(
        std::f64::consts::PI / 180.0,
        "Degrees",
        "deg",
        "",
    ));
    out.extend_from_slice(&legacy_entry(1.0, "Centimeters", "cm", "2,5,2,5"));
    out.extend_from_slice(&legacy_entry(1.0, "Kilograms", "kg", ""));
    out
}

#[test]
fn legacy_v14_ascii_units_are_decoded() {
    let doc = legacy_document(0x14, &legacy_entry(0.0254, "Inches", "in", "2,2,2,2"));
    let scene = scene_units(&doc).unwrap();
    let units = scene.units.unwrap();
    assert_eq!(units.length, UnitSymbol::In);
    assert_eq!(units.angle, Some(UnitSymbol::Deg));
    assert_eq!(units.mass, Some(UnitSymbol::Kg));
    assert!(scene.unrecognized.is_empty());
    assert!(scene.conflicts.is_empty());
}

#[test]
fn legacy_v11_cm_based_length_scale_matches_without_conflict() {
    let doc = legacy_document(0x11, &legacy_entry(0.1, "Millimeters", "mm", "2,5"));
    let scene = scene_units(&doc).unwrap();
    let units = scene.units.unwrap();
    assert_eq!(units.length, UnitSymbol::Mm);
    assert_eq!(units.angle, Some(UnitSymbol::Deg));
    assert_eq!(units.mass, Some(UnitSymbol::Kg));
    assert!(scene.unrecognized.is_empty());
    assert!(scene.conflicts.is_empty());
}

#[test]
fn legacy_v14_pounds_mass_scale_matches_within_tolerance_and_contradiction_conflicts() {
    let make = |mass_scale: f64| {
        let mut out = 0x14_u32.to_le_bytes().to_vec();
        out.resize(48, 0);
        out.extend_from_slice(&legacy_entry(0.0254, "Inches", "in", "2,2,2,2"));
        out.extend_from_slice(&legacy_entry(
            std::f64::consts::PI / 180.0,
            "Degrees",
            "deg",
            "",
        ));
        out.extend_from_slice(&legacy_entry(2540.0, "Inches", "in", "2,2,2,2"));
        out.extend_from_slice(&legacy_entry(mass_scale, "Pounds", "lb", ""));
        out
    };
    let ok = scene_units(&make(0.453_592_432)).unwrap();
    assert_eq!(ok.units.unwrap().mass, Some(UnitSymbol::Lb));
    assert!(ok.conflicts.is_empty());
    assert!(ok.unrecognized.is_empty());

    let bad = scene_units(&make(1.0)).unwrap();
    assert_eq!(bad.units.unwrap().mass, Some(UnitSymbol::Lb));
    assert_eq!(bad.conflicts.len(), 1);
}

#[test]
fn a_stream_without_unit_entries_states_no_scene_units() {
    assert!(scene_units(&name("scene.ics")).is_none());
}

#[test]
fn malformed_utf16_unit_name_is_reported() {
    let mut bad_name = vec![0x01];
    bad_name.extend_from_slice(&0xd800_u16.to_le_bytes());
    let mut payload = 0.001_f64.to_le_bytes().to_vec();
    payload.extend_from_slice(&crate::placement::NAME_MARKER);
    payload.extend_from_slice(&bad_name);
    payload.extend_from_slice(&name("mm"));
    payload.extend_from_slice(&name("0.01"));
    let scene = scene_units(&payload).unwrap();
    assert!(scene
        .unrecognized
        .iter()
        .any(|note| note.contains("malformed UTF-16LE")));
}
