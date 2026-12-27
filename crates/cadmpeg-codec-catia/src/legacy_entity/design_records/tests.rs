// SPDX-License-Identifier: Apache-2.0
//! Design-record reading over synthetic runs.

use super::{DesignRecord, DesignRecords, FieldValue, Scalar};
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

#[test]
fn a_truncated_real_list_becomes_other_instead_of_a_partial_list() {
    let mut run = Run::new(&[]);
    run.identity(1).head("Pad", 10);
    run.identity(2)
        .name("Values")
        .selector(7)
        .raw(&[0xe8, 0xe0, 0x07, 0x01, 0x84, 0xe6])
        .raw(&2.5_f64.to_le_bytes())
        .raw(&[0xfe]);
    let bytes = run.closed();
    let records = read(&bytes);
    assert_eq!(
        value(&records.records[1], "Values"),
        Some(&FieldValue::Other)
    );
}
