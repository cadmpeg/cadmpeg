// SPDX-License-Identifier: Apache-2.0

use super::{
    records, PropertyValue, CLASS_TAIL, COPY_VERSION, FEATURE, NAME_MARKER, OBJECT_MARKER,
    PART_CLASS, PART_COPY_CLASS, PROPERTY_MARKER, STRING_PROPERTY,
};
use crate::layout::scene_record_matrix;
use crate::test_support::name;

fn feature(text: &str) -> Vec<u8> {
    let mut out = name(text);
    out.extend_from_slice(&FEATURE);
    out.extend_from_slice(&[0, 0]);
    out
}

fn object(text: &str, version: u32, class: u32) -> Vec<u8> {
    let mut out = name(text);
    out.extend_from_slice(&version.to_le_bytes());
    out.extend_from_slice(&class.to_le_bytes());
    out.extend_from_slice(&CLASS_TAIL);
    out
}

fn utf16(text: &str) -> Vec<u8> {
    format!("{text}\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn property_head(name: &str, kind: u16) -> Vec<u8> {
    let name = utf16(name);
    let mut out = PROPERTY_MARKER.to_vec();
    out.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&name);
    out.extend_from_slice(&kind.to_le_bytes());
    out
}

fn property(name: &str, value: &str) -> Vec<u8> {
    let value = utf16(value);
    let mut out = property_head(name, STRING_PROPERTY);
    out.extend_from_slice(&u32::try_from(value.len()).unwrap().to_le_bytes());
    out.extend_from_slice(&value);
    out
}

fn matrix(rows: [[f64; 3]; 3], t: [f64; 3]) -> Vec<u8> {
    let mut out = Vec::new();
    for row in rows {
        for value in row {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    for value in t {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&1.0_f64.to_le_bytes());
    out
}

fn long_gap() -> Vec<u8> {
    let mut out = vec![0; scene_record_matrix::MATRIX];
    out[scene_record_matrix::FLAG] = scene_record_matrix::FLAG_VALUE;
    out
}

fn scene_record(text: &str, rows: [[f64; 3]; 3], t: [f64; 3]) -> Vec<u8> {
    let mut out = object(text, 2, PART_CLASS);
    out.extend_from_slice(&[1, 0]);
    out.extend_from_slice(&NAME_MARKER);
    out.push(0);
    out.extend(property("ModelGUID", "{0}"));
    out.extend(long_gap());
    out.extend(matrix(rows, t));
    out
}

const IDENTITY: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

#[test]
fn a_matrix_without_an_affine_column_is_dropped() {
    let mut payload = [feature("Block"), scene_record("Part", IDENTITY, [0.0; 3])].concat();
    let last = payload.len() - 8;
    payload[last..].copy_from_slice(&2.0_f64.to_le_bytes());
    let found = records(&payload);
    assert_eq!(found.len(), 1);
    assert!(found[0].transform.is_none());
}

#[test]
fn a_property_of_another_value_type_is_named_and_the_read_continues() {
    let odd_name: Vec<u8> = "Odd\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut odd = PROPERTY_MARKER.to_vec();
    odd.extend_from_slice(&u32::try_from(odd_name.len()).unwrap().to_le_bytes());
    odd.extend_from_slice(&odd_name);
    odd.extend_from_slice(&9_u16.to_le_bytes());
    odd.extend_from_slice(&[0; 8]);
    let payload = [
        feature("Block"),
        object("Part1", 2, PART_CLASS),
        property("Part Number", "P-1"),
        odd,
        property("Description", "after"),
    ]
    .concat();
    let scene = records(&payload);
    assert_eq!(scene.len(), 1);
    assert_eq!(scene[0].unread_property.as_deref(), Some("Odd"));
    let names: Vec<_> = scene[0]
        .properties
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, ["Part Number", "Description"]);
}

#[test]
fn a_version_2_part_copy_record_is_a_part_and_a_version_1_copy_is_a_copy() {
    let mut copy = object("Copy", 2, PART_COPY_CLASS);
    copy.extend(property("ModelGUID", "{1}"));
    copy.extend(vec![0; scene_record_matrix::FLAG]);
    copy.extend(object("", 2, PART_CLASS).split_off(NAME_MARKER.len() + 1));
    copy.extend(property("PartName", "Copied"));
    copy.push(scene_record_matrix::FLAG_VALUE);
    copy.extend(matrix(IDENTITY, [0.03, 0.0, 0.0]));
    let mut link = object("Link", 1, PART_COPY_CLASS);
    link.extend(property("ModelGUID", "{2}"));
    let payload = [
        feature("Block"),
        scene_record("Part", IDENTITY, [0.0; 3]),
        copy,
        link,
        scene_record("Assembly", IDENTITY, [0.0; 3]),
    ]
    .concat();
    let scene = records(&payload);
    let summary: Vec<_> = scene
        .iter()
        .map(|record| (record.name.as_str(), record.is_part(), record.copy))
        .collect();
    assert_eq!(
        summary,
        [
            ("Part", true, false),
            ("Copy", true, false),
            ("Link", true, true),
            ("Assembly", false, false)
        ]
    );
    assert_eq!(
        scene[1].property("PartName"),
        Some(&PropertyValue::Text("Copied".to_owned()))
    );
    assert_eq!(scene[1].transform.unwrap().affine_rows()[0][3], 30.0);
    assert!(scene[1].matrix_searched);
}

#[test]
fn a_fixed_flag_before_values_that_are_not_affine_falls_back_to_the_search() {
    let mut gap = long_gap();
    gap.extend(vec![0xff; 128]);
    gap.push(scene_record_matrix::FLAG_VALUE);
    let payload = [
        feature("Block"),
        object("Part1", 2, PART_CLASS),
        property("ModelGUID", "{0}"),
        gap,
        matrix(IDENTITY, [0.0, 0.0, 0.04]),
    ]
    .concat();
    let scene = records(&payload);
    assert_eq!(scene[0].transform.unwrap().affine_rows()[2][3], 40.0);
    assert!(scene[0].matrix_searched);
}

fn marker(id: u32) -> Vec<u8> {
    let mut out = OBJECT_MARKER.to_vec();
    out.extend_from_slice(&id.to_le_bytes());
    out
}

#[test]
fn an_unnamed_copy_record_is_read_with_its_copy_path() {
    let mut path = vec![0; 12];
    for word in [1_u32, 0x40, 0x57, 0] {
        path.extend_from_slice(&word.to_le_bytes());
    }
    let mut unnamed = NAME_MARKER.to_vec();
    unnamed.push(0);
    let mut header = object("", COPY_VERSION, PART_COPY_CLASS);
    header.drain(..=NAME_MARKER.len());
    unnamed.extend(header);
    unnamed.extend(property("ModelGUID", "{1}"));
    unnamed.extend(long_gap());
    unnamed.extend(matrix(IDENTITY, [0.0; 3]));
    let mut nested = NAME_MARKER.to_vec();
    nested.push(0);
    let mut inner = object("", 0, PART_COPY_CLASS);
    inner.drain(..=NAME_MARKER.len());
    nested.extend(inner);
    let payload = [
        scene_record("Part", IDENTITY, [0.0; 3]),
        marker(0x56),
        path,
        unnamed,
        nested,
    ]
    .concat();
    let scene = records(&payload);
    assert_eq!(scene.len(), 2);
    assert_eq!(scene[1].name, "");
    assert!(scene[1].copy);
    assert_eq!(scene[1].id, Some(0x56));
    assert_eq!(scene[1].paths, [vec![0x40, 0x57]]);
    assert!(scene[1].transform.is_some());
}

#[test]
fn a_part_copy_record_of_an_unknown_version_is_read_and_flagged() {
    let mut copy = object("Copy", 3, PART_COPY_CLASS);
    copy.extend(property("ModelGUID", "{1}"));
    copy.extend(long_gap());
    copy.extend(matrix(IDENTITY, [0.03, 0.0, 0.0]));
    let payload = [
        feature("Block"),
        scene_record("Part", IDENTITY, [0.0; 3]),
        copy,
    ]
    .concat();
    let scene = records(&payload);
    let summary: Vec<_> = scene
        .iter()
        .map(|record| {
            (
                record.name.as_str(),
                record.is_part(),
                record.version_unrecognized,
            )
        })
        .collect();
    assert_eq!(summary, [("Part", true, false), ("Copy", true, true)]);
    assert_eq!(scene[1].transform.unwrap().affine_rows()[0][3], 30.0);
}

#[test]
fn an_unnamed_part_copy_record_of_an_unknown_version_is_read_and_flagged() {
    let mut copy = object("", 3, PART_COPY_CLASS);
    copy.extend(property("ModelGUID", "{1}"));
    copy.extend(long_gap());
    copy.extend(matrix(IDENTITY, [0.03, 0.0, 0.0]));
    let payload = [
        feature("Block"),
        scene_record("Part", IDENTITY, [0.0; 3]),
        copy,
    ]
    .concat();
    let flags: Vec<bool> = records(&payload)
        .iter()
        .map(|record| record.version_unrecognized)
        .collect();
    assert_eq!(flags, [false, true]);
}
