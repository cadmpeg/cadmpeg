// SPDX-License-Identifier: Apache-2.0
//! Value-block parser tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::{groups, tokenize, InlineBytes, Property, ValueBlock, ValueField};
use cadmpeg_core::serde_erase::json;

#[test]
fn inline_bytes_retained_limit_refuses_json_record() {
    let value = InlineBytes::try_from(vec![1, 2, 3]).expect("inline bytes");

    let record = crate::test_support::IdentifiedRecord {
        id: "catia:test:inline-bytes#0",
        value: &value,
    };
    crate::test_support::assert_retained_limit_is_json_length("inline_values", &record);
}
use crate::test_support::test_object_graph::value_block_stream;

use super::parse;

#[test]
fn typed_payloads_hide_embedded_schema_marker_bytes() {
    let payload = [
        0x32, 5, 0, 0, 0, 0x87, 0xe6, 0, 0, 0, 0, 0, 0x32, 0, 0, 0x8e, 0xea, 0x84, 0x32, 1, 2,
        0x87, 0xe8,
    ];
    assert_eq!(
        tokenize(&payload),
        vec![
            ValueField::SchemaSelector {
                ordinal: 5,
                offset: 0,
            },
            ValueField::Binary64 {
                bits: 0x0000_3200_0000_0000,
                offset: 5,
            },
            ValueField::Inline {
                bytes: vec![0x32, 1, 2].try_into().unwrap(),
                offset: 15,
            },
            ValueField::Marker {
                code: 0xe8,
                offset: 21,
            },
        ]
    );
}

#[test]
fn length_framed_byte_strings_hide_marker_shaped_payload_bytes() {
    let payload = [0xe5, 5, 0, 0, 0, 0x32, 0xe8, 0x37, 0xfe, 0x80, 0xfe];
    assert_eq!(
        tokenize(&payload),
        vec![
            ValueField::ByteString {
                bytes: vec![0x32, 0xe8, 0x37, 0xfe, 0x80].into(),
                offset: 0,
            },
            ValueField::Terminator { offset: 10 },
        ]
    );
}

#[test]
fn truncated_length_framed_byte_string_is_not_assigned() {
    let fields = tokenize(&[0xe5, 5, 0, 0, 0, 1]);
    assert!(matches!(
        fields.first(),
        Some(ValueField::Literal {
            value: 0xe5,
            offset: 0
        })
    ));
    assert!(fields
        .iter()
        .all(|field| !matches!(field, ValueField::ByteString { .. })));
}

#[test]
fn truncated_multi_byte_forms_remain_literal() {
    assert_eq!(
        tokenize(&[0x8e, 0xef, 0x84, 1]),
        vec![
            ValueField::Literal {
                value: 0x8e,
                offset: 0,
            },
            ValueField::Literal {
                value: 0xef,
                offset: 1,
            },
            ValueField::Atom {
                value: 4,
                width: 1,
                offset: 2,
            },
            ValueField::Literal {
                value: 1,
                offset: 3,
            },
        ]
    );
}

#[test]
fn native_value_blocks_require_a_complete_adjacent_catalog() {
    let mut bytes = value_block_stream(&[0x81]);
    bytes.extend_from_slice(&[0x7c, 0x02]);

    assert_eq!(parse(&bytes).len(), 1);
    assert!(crate::native::CatiaNative::decode(&bytes)
        .value_blocks
        .is_empty());
}

#[test]
fn serialized_length_must_match_payload() {
    let block = ValueBlock {
        pos: 12,
        payload: vec![0x87, 0xe8],
    };
    let mut wire = json::to_value(&block).unwrap();
    assert_eq!(wire["declared_len"], 8);
    assert_eq!(json::from_value::<ValueBlock>(wire.clone()).unwrap(), block);
    wire["declared_len"] = cadmpeg_core::json!(7);
    assert!(json::from_value::<ValueBlock>(wire).is_err());
}

#[test]
fn serialized_inline_code_must_match_the_inline_byte_count() {
    let bytes = InlineBytes::try_from(vec![1, 2, 3]).unwrap();
    let mut wire = json::to_value(&bytes).unwrap();
    assert_eq!(wire["code"], cadmpeg_core::json!(0xea));
    assert_eq!(
        json::from_value::<InlineBytes>(wire.clone()).unwrap(),
        bytes
    );

    wire["code"] = cadmpeg_core::json!(0xeb);
    let error = json::from_value::<InlineBytes>(wire)
        .expect_err("inline code disagreeing with the byte count");
    assert!(error.to_string().contains("code"), "{error}");
}

#[test]
fn inline_bytes_serialization_refuses_wrapped_length() {
    let bytes = InlineBytes(vec![0; 256].into());
    assert!(json::to_value(&bytes).is_err());
}

fn property<'b>(key: usize, value: &'b [u8], inline: Option<&'b [u8]>) -> Property<'b> {
    Property { key, value, inline }
}

#[test]
fn a_group_holds_the_counted_properties_of_one_entity() {
    let payload = [
        0x82, 0x38, 0x8e, 0xe8, 0x84, 0x09, 0x81, 0x83, 0x32, 0x06, 0, 0, 0, 0x8e, 0xeb, 0x97, 1,
        2, 3, 4, 0x39, 0x81,
    ];
    assert_eq!(
        groups(&payload),
        Some(vec![
            vec![property(4, &[0x8e, 0xe8, 0x84, 0x09], Some(&[0x09]))],
            vec![],
            vec![
                property(5, &[0x8e, 0xeb, 0x97, 1, 2, 3, 4], Some(&[1, 2, 3, 4])),
                property(5, &[0x81], None)
            ],
        ])
    );
    assert_eq!(groups(&[]), Some(vec![]));
}

#[test]
fn each_property_value_form_has_one_length() {
    let mut double = vec![0x87, 0xe6];
    double.extend(2.5_f64.to_le_bytes());
    for value in [
        &[0x81][..],
        &[0x83, 0xd1, 0x90],
        &[0x86, 0x80, 1, 0, 0, 0],
        &double,
        &[0x87, 0xe7],
        &[0x87, 0xe9],
        &[0x8c, 0x34],
        &[0x8f, 0x32, 1, 0, 0, 0],
        &[0x8d, 0x83, 0x87, 0xe8, 0x8d, 0x82, 0x81],
        &[0x8e, 0xe5, 2, 0, 0, 0, 0xaa, 0xbb],
        &[0xe5, 1, 0, 0, 0, 0xaa],
    ] {
        let payload = [&[0x83, 0x38], value, &[0x39, 0x81]].concat();
        assert_eq!(
            groups(&payload),
            Some(vec![vec![
                property(4, value, None),
                property(5, &[0x81], None)
            ]]),
            "{value:02x?}"
        );
        assert_eq!(
            groups(&payload[..=value.len()]),
            None,
            "a value without its last byte: {value:02x?}"
        );
    }
}

#[test]
fn a_byte_outside_the_groups_leaves_the_block_unread() {
    for payload in [
        &[0x82][..],
        &[0x82, 0x38],
        &[0x82, 0x38, 0x90],
        &[0x82, 0x38, 0x8e, 0xeb, 0x84, 1, 2, 3],
        &[0x82, 0x38, 0x81, 0x38],
        &[0x82, 0x38, 0xe5, 0xff, 0xff, 0xff, 0xff],
    ] {
        assert_eq!(groups(payload), None, "{payload:02x?}");
    }
    let nested = [&[0x82, 0x38][..], &[0x8d, 0x82].repeat(40), &[0x81]].concat();
    assert_eq!(groups(&nested), None);
}

#[test]
fn extended_inline_type_04_consumes_its_bytes_without_supplying_attributes() {
    let body = vec![0x05u8; 20];
    let mut payload = vec![0x83, 0x38, 0x8e, 0xfb, 0x04];
    payload.extend_from_slice(&body);
    payload.extend_from_slice(&[0x39, 0x81]);
    let mut expected_raw = vec![0x8e, 0xfb, 0x04];
    expected_raw.extend_from_slice(&body);
    assert_eq!(
        groups(&payload),
        Some(vec![vec![
            property(4, &expected_raw, None),
            property(5, &[0x81], None),
        ]])
    );

    // Wrong type byte, truncated payload, and codes outside F0..=FD stay unread.
    let mut wrong_type = payload.clone();
    wrong_type[4] = 0x84;
    assert_eq!(groups(&wrong_type), None);
    assert_eq!(groups(&payload[..payload.len() - 3]), None);
    for code in [0xfe, 0xff] {
        let mut bad_code = payload.clone();
        bad_code[3] = code;
        assert_eq!(groups(&bad_code), None, "{code:#x}");
    }
}
