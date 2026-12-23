// SPDX-License-Identifier: Apache-2.0
//! Design-record reading over synthetic runs.

use super::{DesignRecord, DesignRecords, FieldValue, NodeKey, Scalar};
use crate::test_support::test_legacy_run::{parse_runs, Run};

fn read(bytes: &[u8]) -> DesignRecords<'_> {
    let runs = parse_runs(bytes);
    let [run] = runs.as_slice() else {
        panic!("one legacy run");
    };
    super::read(bytes, run)
}

fn value<'r, 'a>(record: &'r DesignRecord<'a>, role: &str) -> Option<&'r FieldValue<'a>> {
    record.field(role).map(|field| &field.value)
}

/// A body, a pad, and a fillet of the pad's result.
fn filleted_pad() -> Run {
    let mut run = Run::new(&[]);
    run.identity(1).head("MechanicalTool", 30);
    run.identity(2)
        .object("ResultOUT", 21, 0xd8)
        .head("Pad", 10);
    run.identity(3)
        .object("ResultOUT", 11, 0xd8)
        .head("Solid", 11);
    run.identity(4).head("EdgeFillet", 20);
    run.identity(5)
        .object("ResultIN", 11, 0xd4)
        .object("ResultOUT", 21, 0xd8)
        .head("Solid", 21);
    run.identity(6);
    run
}

fn classes<'r>(records: &'r DesignRecords<'_>) -> Vec<(u32, Option<(&'r str, bool)>)> {
    records
        .records
        .iter()
        .map(|record| {
            (
                record.entity_id,
                record
                    .class
                    .as_ref()
                    .map(|class| (class.name.as_str(), class.literal)),
            )
        })
        .collect()
}

#[test]
fn a_record_head_names_the_next_identity() {
    let bytes = filleted_pad().closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(
        classes(&records),
        vec![
            (1, None),
            (2, Some(("MechanicalTool", true))),
            (3, Some(("Pad", true))),
            (4, Some(("Solid", true))),
            (5, Some(("EdgeFillet", true))),
            (6, Some(("Solid", false))),
        ]
    );
}

#[test]
fn a_reference_outside_the_table_leaves_the_run_unresolved() {
    let mut run = filleted_pad();
    run.bytes.push(0xf0);
    run.selector(5);
    run.bytes.extend([0xe8, 0xd4, 0x17, 0x01, 0xfe, 0xfe]);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(!records.resolved);
    assert_eq!(
        classes(&records)[4..],
        [(5, Some(("EdgeFillet", true))), (6, None)]
    );
}

#[test]
fn stream_header_texts_are_the_first_table_entries() {
    let mut run = Run::new(&["NOTHING-CNEXTINFOS", "release text"]);
    run.identity(1).head("Pad", 10);
    run.identity(2)
        .object("ResultOUT", 11, 0xd8)
        .head("Pad", 20);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(
        classes(&records),
        vec![
            (1, None),
            (2, Some(("Pad", true))),
            (3, Some(("Pad", false))),
        ]
    );
}

#[test]
fn an_entry_past_the_byte_range_takes_a_wide_reference() {
    let mut run = Run::new(&[]);
    run.identity(1);
    for index in 0..220 {
        run.object(&format!("Role{index}"), 5, 0xc0);
    }
    run.head("Pad", 10);
    run.identity(2)
        .object("Role219", 5, 0xc0)
        .text("Role1", "Role218")
        .string(Some("Role217"))
        .head("Pad", 20);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    let record = &records.records[1];
    assert_eq!(record.text("Role1"), Some("Role218"));
    assert!(matches!(
        record.typed().and_then(|typed| typed.value),
        Some(Scalar::Text(text)) if text.utf8() == Some("Role217")
    ));
    assert_eq!(
        classes(&records)[1..],
        [(2, Some(("Pad", true))), (3, Some(("Pad", false)))]
    );
}

#[test]
fn text_and_octet_values_keep_the_table_order() {
    let mut run = Run::new(&[]);
    run.identity(1);
    run.name("body").selector(7);
    run.bytes.extend([0xe8, 0x00, 0x12, 0x01]);
    run.name("a*2\n");
    run.bytes.push(0xfe);
    run.name("Digest").selector(7);
    run.bytes
        .extend([0xe8, 0xe0, 0x0a, 0x01, 0x85, 0x81, 0x03, b'x', b'y', 0x80]);
    run.bytes.push(0xfe);
    run.bytes.extend([0xfe, 0x84, 0x96, 0x82]);
    run.name("LENGTH");
    run.bytes.push(0xe6);
    run.bytes.extend(12.5_f64.to_le_bytes());
    run.head("Pad", 10);
    run.identity(2).head("LENGTH", 20);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(
        classes(&records)[1..],
        [(2, Some(("Pad", true))), (3, Some(("LENGTH", false)))]
    );
}

#[test]
fn a_page_selector_and_four_unequal_words_close_a_record_head() {
    let mut run = Run::new(&[]);
    run.identity(1);
    run.bytes.push(0x00);
    run.name("Pad");
    run.bytes.extend([0xd1, 0x01]);
    run.selector(9).selector(9).selector(800);
    run.bytes.extend([0x00, 0x01, 0x00, 0x82]);
    run.identity(2);
    run.bytes.push(0x00);
    run.name("Formula.1").selector(1).selector(2).selector(3);
    run.selector(6000);
    run.bytes.extend([0x00, 0x05, 0x82]);
    run.identity(3);
    assert_eq!(
        classes(&read(&run.closed()))[1..],
        [(2, Some(("Pad", true))), (3, Some(("Formula.1", true)))]
    );
}

#[test]
fn a_sixteen_byte_stamp_and_a_nonzero_tail_close_a_record_head() {
    let mut run = Run::new(&[]);
    run.identity(1);
    run.bytes.push(0x00);
    run.name("Shaft").selector(12).selector(7).selector(8);
    run.bytes.extend([0xfe, 0xf6]);
    run.bytes.extend([0x3c; 16]);
    run.bytes.extend([0x21, 0x00, 0x82]);
    run.identity(2);
    run.bytes.push(0x00);
    run.name("Groove").selector(13).selector(7).selector(8);
    run.selector(900);
    run.bytes.extend([0x5b, 0x01, 0x00, 0x82]);
    run.identity(3);
    assert_eq!(
        classes(&read(&run.closed())),
        vec![
            (1, None),
            (2, Some(("Shaft", true))),
            (3, Some(("Groove", true))),
        ]
    );
}

#[test]
fn a_field_keeps_its_selector_and_its_value() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Circle", 10);
    run.identity(2).object("Profile", 40, 0xd4);
    run.object("StartPoint", 41, 0xc0);
    run.integer("Rev", 1);
    run.reals("DataBloc", &[2.5, 1.0, 0.0, -1.0]);
    run.octets("MngFlgs", &[2]);
    let bytes = run.closed();
    let records = read(&bytes);
    let circle = &records.records[1];
    let selector = |role| circle.field(role).map(|field| field.selector);
    assert_eq!(selector("Profile"), Some(40));
    assert_eq!(selector("StartPoint"), Some(41));
    assert_eq!(value(circle, "Profile"), Some(&FieldValue::Other));
    assert_eq!(value(circle, "Rev"), Some(&FieldValue::Integer(1)));
    assert_eq!(circle.reals("DataBloc"), [2.5, 1.0, 0.0, -1.0]);
    assert_eq!(value(circle, "MngFlgs"), Some(&FieldValue::Octets(&[2])));
}

#[test]
fn a_value_record_stores_one_typed_value() {
    let mut run = Run::new(&[]);
    run.identity(1).value_head("Depth", 12);
    run.identity(2)
        .real_value("LENGTH", 12.5)
        .value_head("Type", 13);
    run.identity(3).integer_value("PrismLimitType", 4);
    let bytes = run.closed();
    let records = read(&bytes);
    let [_, depth, limit] = records.records.as_slice() else {
        panic!("three records");
    };
    assert_eq!(
        (depth.class.as_ref(), depth.value_name),
        (None, Some("Depth"))
    );
    let typed = depth.typed().expect("one length");
    assert_eq!(
        (typed.name(), typed.value),
        (Some("LENGTH"), Some(Scalar::Real(12.5)))
    );
    let typed = limit.typed().expect("one limit kind");
    assert_eq!(
        (typed.name(), typed.value),
        (Some("PrismLimitType"), Some(Scalar::Integer(4)))
    );
}

#[test]
fn an_early_version_stores_two_selectors_and_no_byte_after_a_type() {
    for big_endian in [false, true] {
        let mut run = Run::in_form(9, big_endian, &["release text"]);
        run.identity(1).head("Line", 10);
        run.identity(2)
            .reals("DataBloc", &[2.5, -1.0])
            .value_head("Depth", 300);
        run.identity(3).real_value("LENGTH", 12.5);
        let bytes = run.closed();
        let records = read(&bytes);
        assert!(records.resolved);
        assert_eq!(records.records[1].reals("DataBloc"), [2.5, -1.0]);
        let depth = &records.records[2];
        assert_eq!(depth.value_name, Some("Depth"));
        let typed = depth.typed().expect("one length");
        assert_eq!(
            (typed.name(), typed.value),
            (Some("LENGTH"), Some(Scalar::Real(12.5)))
        );
    }
}

#[test]
fn the_last_byte_of_a_value_is_no_head_marker() {
    let mut run = Run::in_form(13, true, &[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).reals("DataBloc", &[2.5]);
    run.bytes.pop();
    run.name("ResultOUT").selector(11);
    run.bytes.extend([0xe8, 0xd8, 0x17, 0x01, 0xfe, 0xfe]);
    run.head("Solid", 11);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert!(records.records[1].field("ResultOUT").is_some());
}

#[test]
fn a_grouped_field_stores_one_byte_before_its_value() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).name("Memo").selector(7);
    run.bytes.extend([0xe9, 0xc0, 0x1c, 0x44, 0x01, 0x83, 0xfe]);
    run.head("Solid", 11);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(
        value(&records.records[1], "Memo"),
        Some(&FieldValue::Integer(2))
    );
}

#[test]
fn a_qualifier_with_a_control_character_is_a_table_entry() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).integer("Rev", 1).name("one\ntwo");
    run.integer("Memo", 1).head("Pad", 11);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(classes(&records)[2], (3, Some(("Pad", false))));
}

/// Each production stores a text that a later name selects.
#[test]
fn a_qualifier_a_packed_text_and_an_unnamed_type_keep_the_table_order() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2).integer("Rev", 1).name("3 axes");
    run.name("Packed").selector(7);
    run.raw(&[0xe8, 0x00, 0x1d, 0x01, 0x00, 60, 0, 0, 0]);
    run.wide_text(&"v ".repeat(30));
    run.raw(&[0xfe, 0x84, 0x81, 0x82]);
    run.integer("Memo", 1).head("Pad", 11);
    run.identity(3).integer("Memo", 2);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(classes(&records)[2], (3, Some(("Pad", false))));
    assert_eq!(
        value(&records.records[2], "Memo"),
        Some(&FieldValue::Integer(2))
    );
}

#[test]
fn each_token_form_stores_its_own_range_of_values() {
    for value in [0, 79, 80, 81, 255, 256, 5119, 5120, 70_000] {
        let mut run = Run::new(&[]);
        run.identity(1).head("Limit", value + 1);
        run.identity(2)
            .object("Type", value + 1, 0xd4)
            .integer("Rev", value)
            .value_head("Type", 7);
        run.identity(3).integer_value("PrismLimitType", value);
        let bytes = run.closed();
        let records = read(&bytes);
        let [_, limit, kind] = records.records.as_slice() else {
            panic!("three records");
        };
        let stored = i32::try_from(value).expect("a small value");
        assert_eq!(
            limit.field("Type").map(|field| field.selector),
            Some(value + 1)
        );
        assert_eq!(
            self::value(limit, "Rev"),
            Some(&FieldValue::Integer(stored))
        );
        assert_eq!(
            kind.typed().expect("one kind").value,
            Some(Scalar::Integer(stored))
        );
    }
}

#[test]
fn an_octet_list_ends_before_the_byte_after_its_last_octet() {
    for count in [79, 80, 81, 300] {
        let mut run = Run::new(&[]);
        run.identity(1).head("Line", 10);
        run.identity(2)
            .octets("Memo", &vec![0x41; count])
            .integer("Rev", 1);
        let bytes = run.closed();
        let records = read(&bytes);
        let line = &records.records[1];
        let octets = vec![0x41; count];
        assert_eq!(value(line, "Memo"), Some(&FieldValue::Octets(&octets)));
        assert_eq!(value(line, "Rev"), Some(&FieldValue::Integer(1)));
    }
}

#[test]
fn a_truncated_identity_list_becomes_other_instead_of_a_partial_list() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Family", 7);
    run.typed_identity(2, &[0x81])
        .name("_ToProxies")
        .selector(7)
        .raw(&[
            0xe8, 0xe0, 0x18, 0x01, 0x84, 0x81, 0x81, 0xe5, 3, 0, 0, 0, 1, 2, 3, 0x81, 0xe5, 5, 0,
            0, 0, 1,
        ]);
    let bytes = run.closed();
    let records = read(&bytes);
    assert_eq!(
        value(&records.records[1], "_ToProxies"),
        Some(&FieldValue::Other)
    );
}

#[test]
fn a_typed_value_of_each_type_reads_its_value() {
    let mut run = Run::new(&[]);
    run.identity(1)
        .plain_real(1.0)
        .plain_real(0.0)
        .plain_real(-1.0)
        .plain_real(2.5)
        .plain_integer(300)
        .string(None)
        .string(Some("two\nlines"))
        .integer("Rev", 1);
    let bytes = run.closed();
    let records = read(&bytes);
    let record = &records.records[0];
    let values = record
        .typed
        .iter()
        .map(|typed| typed.value)
        .collect::<Vec<_>>();
    assert_eq!(
        values,
        [
            Some(Scalar::Real(1.0)),
            Some(Scalar::Real(0.0)),
            Some(Scalar::Real(-1.0)),
            Some(Scalar::Real(2.5)),
            Some(Scalar::Integer(300)),
            None,
            Some(Scalar::Text(super::Name::Text(b"two\nlines"))),
        ]
    );
    assert_eq!(value(record, "Rev"), Some(&FieldValue::Integer(1)));
    assert_eq!(record.typed(), None);
}

/// The marker of a head and the first byte of its class can read as a text.
#[test]
fn a_marker_before_a_head_is_no_text() {
    let mut run = Run::new(&["ab"]);
    run.identity(1).integer("Rev", 1);
    run.value_head("ab", 7);
    run.identity(2).real_value("LENGTH", 2.5);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(records.records[1].value_name, Some("ab"));
}

#[test]
fn a_list_of_integers_and_a_stored_identity_are_values() {
    let mut run = Run::new(&[]);
    run.identity(1)
        .name("ReportName")
        .selector(7)
        .raw(&[0xe8, 0xe0, 0x1c, 0x01, 0x83, 0x81, 0x85, 0x86, 0xfe])
        .name("Link")
        .selector(7)
        .raw(&[0xe8, 0xc0, 0x18])
        .name("Holder")
        .raw(&[0xe5, 3, 0, 0, 0, 0x11, 0xe8, 0x07, 0xfe])
        .integer("Rev", 1);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    let record = &records.records[0];
    assert_eq!(record.fields.len(), 3);
    assert_eq!(
        value(record, "ReportName"),
        Some(&FieldValue::Integers(vec![4, 5]))
    );
    assert_eq!(
        value(record, "Link"),
        Some(&FieldValue::Identity(&[0x11, 0xe8, 0x07]))
    );
}

/// The key of a location node is a text with its length, or integers.
#[test]
fn an_unnamed_record_states_the_key_of_its_node() {
    for (stored, key) in [
        (vec![0x81], NodeKey::None),
        (
            vec![0x87, 0x83, 0x81, 0x81, 0x81, 0xb2, 0xb3],
            NodeKey::Text("12".to_owned()),
        ),
        (vec![0x85, 0x89, 0x81, 0x81, 0x81], NodeKey::Numbers),
    ] {
        let mut run = Run::new(&[]);
        run.identity(1).unnamed_head(7);
        run.raw(&[0xea, 2, 0, 0, 0, 0x82, 0x81, 0x82])
            .name("Holder")
            .name("data")
            .raw(&stored)
            .raw(&[0x81, 0xfe]);
        let bytes = run.closed();
        assert_eq!(read(&bytes).records[1].key, Some(key));
    }
}

#[test]
fn a_big_endian_wide_reference_selects_its_entry() {
    let mut run = Run::in_form(13, true, &[]);
    run.identity(1);
    for index in 0..220 {
        run.object(&format!("Role{index}"), 5, 0xc0);
    }
    run.head("Pad", 10);
    run.identity(2)
        .object("Role219", 5, 0xc0)
        .text("Role1", "Role218")
        .head("Pad", 20);
    run.identity(3);
    let bytes = run.closed();
    let records = read(&bytes);
    assert!(records.resolved);
    assert_eq!(records.records[1].text("Role1"), Some("Role218"));
    assert_eq!(
        classes(&records)[1..],
        [(2, Some(("Pad", true))), (3, Some(("Pad", false)))]
    );
}
