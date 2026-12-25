// SPDX-License-Identifier: Apache-2.0
//! Named values of synthetic entity records.

use super::{named_value, StoredValue, ValueSuffix};
use crate::catalog::{Catalog, CatalogEntry};
use crate::native::{CatiaCatalog, CatiaNative};
use crate::test_support::test_object_graph::{
    catalog_stream, entity_table_record_with_definition_and_value, object_graph_from_records,
    object_graph_record,
};

const LENGTH: u8 = 0x37;
const INTEGER: u8 = 0x39;
const NAME: u8 = 0x3a;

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
fn a_record_with_another_class_in_its_suffix_has_no_named_value() {
    let suffix = [0x85, 0x96, 0x82, LENGTH, 0xe7];
    assert_eq!(value(INTEGER, &suffix), None);
    let native = native(0, LENGTH, &suffix);
    assert_eq!(
        named_value(&native.entity_records[0], &native.catalogs[0]),
        None
    );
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
