// SPDX-License-Identifier: Apache-2.0

use super::{PropertyBlock, PropertyValue};
use crate::test_support::lp_ascii;

/// A present block with a property of each type and one byte behind it.
fn block_of_each_type() -> Vec<u8> {
    let mut wide = 2_u32.to_le_bytes().to_vec();
    wide.extend("ab".encode_utf16().flat_map(u16::to_le_bytes));
    let mut text = Vec::new();
    lp_ascii(&mut text, "a b");
    let mut reference = Vec::new();
    crate::test_support::push_marked_reference(&mut reference, 7);
    let properties: [(&str, &str, Vec<u8>); 6] = [
        ("SelfGated", "IntrinsicMetaTypebool", vec![1]),
        (
            "pt_tag",
            "IntrinsicMetaTypeuint64",
            9_u64.to_le_bytes().to_vec(),
        ),
        (
            "Depth",
            "IntrinsicMetaTypedouble",
            0.5_f64.to_le_bytes().to_vec(),
        ),
        ("ResolutionTime", "IntrinsicMetaTypeHString", text),
        ("Name", "IntrinsicMetaTypeIString", wide),
        ("Target", "StrongRefMetaType", reference),
    ];
    let mut bytes = vec![1];
    bytes.extend_from_slice(&u32::try_from(properties.len()).unwrap().to_le_bytes());
    for (key, kind, value) in properties {
        lp_ascii(&mut bytes, key);
        lp_ascii(&mut bytes, kind);
        bytes.extend_from_slice(&value);
    }
    bytes.push(0xff);
    bytes
}

#[test]
fn a_block_reads_each_value_type_and_ends_behind_its_last_property() {
    let bytes = block_of_each_type();
    let block = PropertyBlock::read(&bytes, 0).unwrap();
    assert_eq!(block.count(), 6);
    assert_eq!(block.end(), bytes.len() - 1);
    assert_eq!(block.unsigned("pt_tag"), Some(9));
    assert_eq!(block.unsigned("Depth"), None);
    assert_eq!(block.unsigned("crv_primary_id"), None);
    let value = |key: &str| block.find(key).unwrap().value;
    assert!(matches!(value("SelfGated"), PropertyValue::Bool(true)));
    assert!(matches!(value("Depth"), PropertyValue::Real(0.5)));
    assert!(matches!(
        value("ResolutionTime"),
        PropertyValue::Text(b"a b")
    ));
    assert!(matches!(
        value("Name"),
        PropertyValue::WideText(text) if text.to_owned_string() == "ab"
    ));
    assert!(matches!(value("Target"), PropertyValue::Reference));
    let depth = block.find("Depth").unwrap().value_at;
    assert_eq!(bytes[depth..depth + 8], 0.5_f64.to_le_bytes());
}

#[test]
fn an_absent_and_an_empty_block_store_no_property() {
    let absent = PropertyBlock::read(&[0, 5], 0).unwrap();
    assert_eq!((absent.count(), absent.end()), (0, 1));
    let empty = PropertyBlock::read(&[1, 0, 0, 0, 0, 5], 0).unwrap();
    assert_eq!((empty.count(), empty.end()), (0, 5));
}

#[test]
fn a_block_outside_its_form_does_not_read() {
    let bytes = block_of_each_type();
    assert!(PropertyBlock::read(&[2, 0, 0, 0, 0], 0).is_none());
    assert!(PropertyBlock::read(&bytes[..bytes.len() - 2], 0).is_none());
    let mut count = bytes.clone();
    count[1..5].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PropertyBlock::read(&count, 0).is_none());
    let mut kind = bytes;
    let at = kind
        .windows(4)
        .position(|window| window == b"bool")
        .unwrap();
    kind[at..at + 4].copy_from_slice(b"byte");
    assert!(PropertyBlock::read(&kind, 0).is_none());
}
