// SPDX-License-Identifier: Apache-2.0
//! Named values of synthetic entity records.

use super::{named_value, NamedValue, StoredValue, ValueSuffix};
use crate::catalog::{Catalog, CatalogEntry};
use crate::native::{CatiaCatalog, CatiaNative};
use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
    object_graph_record,
};

const LENGTH: u8 = 0x37;
const STRING: u8 = 0x38;
const INTEGER: u8 = 0x39;
const NAME: u8 = 0x3a;
const BOOLEAN: u8 = 0x3b;

/// A record whose class is the entry `class` and whose suffix is `suffix`.
fn native(lead: u8, class: u8, suffix: &[u8]) -> CatiaNative {
    native_with_definition(lead, &[0x00, 0x08, class, NAME], suffix)
}

fn native_with_definition(lead: u8, definition: &[u8], suffix: &[u8]) -> CatiaNative {
    let mut bytes = entity_table_record_with_definition_and_value(1, definition, &[0xfe]);
    bytes[6] = lead;
    bytes.extend_from_slice(suffix);
    let len = u32::try_from(bytes.len()).expect("bounded entity record");
    bytes[2..6].copy_from_slice(&len.to_le_bytes());
    bytes.push(0xde);
    bytes.extend(object_graph_from_records(&[object_graph_record(
        &[0x14, 0x01, 0x85, 0x82],
        &[0xfe],
    )]));
    bytes.extend(catalog_stream(&[
        "catalogManager",
        "catalogLinks",
        "",
        "LENGTH",
        "String",
        "Integer",
        "Wall",
        "Boolean",
    ]));
    CatiaNative::decode(&bytes)
}

fn value(class: u8, suffix: &[u8]) -> Option<StoredValue<'static>> {
    let native = native(2, class, suffix);
    let named = named_value(&native.entity_records[0], &native.catalogs[0])?;
    assert_eq!(named.name, "Wall");
    Some(match named.value {
        StoredValue::Text(text) => StoredValue::Text(match text {
            "Wall" => "Wall",
            text => panic!("another entry: {text}"),
        }),
        StoredValue::Real(value) => StoredValue::Real(value),
        StoredValue::Integer(value) => StoredValue::Integer(value),
        StoredValue::Boolean(value) => StoredValue::Boolean(value),
        StoredValue::Unread => StoredValue::Unread,
    })
}

#[test]
fn a_value_has_the_type_and_the_name_of_its_definition() {
    let mut suffix = vec![0xd1, 0x90, 0x96, 0x82, LENGTH, 0xe6];
    suffix.extend(12.5_f64.to_le_bytes());
    let native = native(2, LENGTH, &suffix);
    assert_eq!(
        named_value(&native.entity_records[0], &native.catalogs[0]),
        Some(NamedValue {
            value_type: "LENGTH",
            name: "Wall",
            value: StoredValue::Real(12.5),
        })
    );
}

#[test]
fn each_value_token_has_one_reading() {
    let suffix = |class, value: &[u8]| {
        let kind = match class {
            LENGTH => 0x96,
            STRING => 0x93,
            _ => 0x9d,
        };
        [&[0x85, kind, 0x82, class], value].concat()
    };
    let nan = [&[0xe6][..], &f64::NAN.to_le_bytes()].concat();
    let wide = [&[0x85, 0x96, 0x82, 0x32, 4, 0, 0, 0][..], &[0xe7]].concat();
    assert_eq!(value(LENGTH, &wide), Some(StoredValue::Real(1.0)));
    for (class, token, expected) in [
        (LENGTH, &[0xe7][..], StoredValue::Real(1.0)),
        (LENGTH, &[0xe8, 0x81, 0x52], StoredValue::Real(0.0)),
        (LENGTH, &[0xe9], StoredValue::Real(-1.0)),
        (LENGTH, &nan, StoredValue::Unread),
        (LENGTH, &[], StoredValue::Unread),
        (LENGTH, &[0xe7, 0x81], StoredValue::Unread),
        (BOOLEAN, &[0x82], StoredValue::Boolean(false)),
        (BOOLEAN, &[0x83], StoredValue::Boolean(true)),
        (BOOLEAN, &[0x81], StoredValue::Unread),
        (STRING, &[NAME], StoredValue::Text("Wall")),
        (STRING, &[0x32, 7, 0, 0, 0], StoredValue::Text("Wall")),
        (STRING, &[], StoredValue::Unread),
        (INTEGER, &[0x84], StoredValue::Integer(3)),
        (
            INTEGER,
            &[0x80, 0xfe, 0xff, 0xff, 0xff],
            StoredValue::Integer(-2),
        ),
    ] {
        assert_eq!(
            value(class, &suffix(class, token)),
            Some(expected),
            "{class:02x} {token:02x?}"
        );
    }
    let zero_frame = [&[0xe7, 0xfe, 0xf6][..], &[0; 16]].concat();
    assert_eq!(
        value(LENGTH, &suffix(LENGTH, &zero_frame)),
        Some(StoredValue::Real(1.0))
    );
}

#[test]
fn a_record_with_another_class_in_its_suffix_has_no_named_value() {
    let suffix = [0x85, 0x96, 0x82, LENGTH, 0xe7];
    assert_eq!(value(INTEGER, &suffix), None);
    let native = native(0, LENGTH, &suffix);
    assert_eq!(
        named_value(&native.entity_records[0], &native.catalogs[0]),
        None
    );
}

#[test]
fn an_empty_class_slot_leaves_the_type_to_the_definition() {
    let slot = [0x85, 0x9d, 0x82, 0xfe, 0x8b];
    assert_eq!(value(INTEGER, &slot), Some(StoredValue::Integer(10)));
}

#[test]
fn a_definition_that_is_not_compact_states_the_role_of_the_value() {
    let role = [&[NAME, 0x80, 1, 2, 3, 0][..], &[0x00, 0x10, 0x00]].concat();
    let suffix = [0x84, 0x96, 0x82, LENGTH, 0xe7];
    let native = native_with_definition(2, &role, &suffix);
    assert_eq!(
        named_value(&native.entity_records[0], &native.catalogs[0]),
        Some(NamedValue {
            value_type: "LENGTH",
            name: "Wall",
            value: StoredValue::Real(1.0),
        })
    );
    let untyped = native_with_definition(2, &role, &[0x84, 0x96, 0x82, 0xfe, 0xe7]);
    assert_eq!(
        named_value(&untyped.entity_records[0], &untyped.catalogs[0]),
        None
    );
}

#[test]
fn a_suffix_can_omit_the_class_of_a_value_that_has_a_reading() {
    assert_eq!(
        value(STRING, &[0x85, 0x93, 0x82, 0xfe, NAME, 0x81, 0x52]),
        Some(StoredValue::Text("Wall"))
    );
    assert_eq!(
        value(LENGTH, &[0x85, 0x96, 0x82, 0xfe, 0xe7]),
        Some(StoredValue::Real(1.0))
    );
    let frame = [&[0x85, 0x96, 0x82, 0xfe, 0xf6][..], &[0; 16]].concat();
    assert_eq!(value(LENGTH, &frame), None);
}

/// A catalog of `count` entries, `entry 0` the first.
fn catalog(count: usize) -> CatiaCatalog {
    CatiaCatalog::from_source(Catalog {
        pos: 0,
        total_len: 0,
        entries: (0..)
            .take(count)
            .map(|ordinal| CatalogEntry {
                ordinal,
                pos: 0,
                value: format!("entry {ordinal}"),
            })
            .collect(),
    })
}

/// The type token selects the form of the value.
#[test]
fn a_text_value_with_the_tag_of_a_real_opcode_is_text() {
    let catalog = catalog(181);
    let value = |kind, tag| {
        ValueSuffix::of(&[0x85, kind, 0x82, 0x35, tag], &catalog)
            .expect("a value suffix")
            .value
    };
    for (tag, entry) in [
        (0xe6, "entry 178"),
        (0xe7, "entry 179"),
        (0xe8, "entry 180"),
    ] {
        assert_eq!(value(0x93, tag), StoredValue::Text(entry), "{tag:02x}");
    }
    for kind in [0x88, 0x96] {
        assert_eq!(value(kind, 0xe7), StoredValue::Real(1.0), "{kind:02x}");
    }
    for kind in [0x92, 0x9d] {
        assert_eq!(value(kind, 0x84), StoredValue::Integer(3), "{kind:02x}");
    }
    assert_eq!(value(0x90, 0x84), StoredValue::Unread);
}

#[test]
fn a_value_suffix_can_name_no_class() {
    assert_eq!(
        ValueSuffix::of(&[0x85, 0x9d, 0x81, 0xfe, 0x83], &catalog(0)),
        Some(ValueSuffix {
            class: None,
            value: StoredValue::Integer(2),
        })
    );
}
