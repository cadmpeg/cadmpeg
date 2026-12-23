// SPDX-License-Identifier: Apache-2.0
//! Value-block parser tests over synthetic CATPart streams.

#![allow(clippy::doc_markdown)]

use super::{groups, tokenize, InlineBytes, InlineBytesWire, Property, ValueBlock, ValueField};
use cadmpeg_core::serde_erase::json;

#[test]
fn inline_bytes_borrowed_wire_preserves_json_bytes() {
    let value = InlineBytes::try_from(vec![1, 2, 3]).expect("inline bytes");
    let owned: InlineBytesWire = value.clone().into();
    assert_eq!(
        json::to_vec(&value).expect("borrowed inline JSON"),
        json::to_vec(&owned).expect("owned inline JSON")
    );
}

#[test]
fn inline_bytes_retained_limit_refuses_json_record() {
    #[derive(serde::Serialize)]
    struct Record<'a> {
        id: &'static str,
        #[serde(flatten)]
        value: &'a InlineBytes,
    }
    let value = InlineBytes::try_from(vec![1, 2, 3]).expect("inline bytes");

    let record = Record {
        id: "catia:test:inline-bytes#0",
        value: &value,
    };
    let arena_name = "inline_values";
    let json_len = json::to_vec(&record).expect("inline JSON").len();
    let limit = u64::try_from(json_len - 1).expect("small JSON");
    let refused = crate::test_support::with_retained_limit(limit, |ctx| {
        let mut namespace = cadmpeg_ir::NativeNamespace::default();
        namespace.set_arena(ctx, arena_name, std::slice::from_ref(&record))
    });
    let error = refused.expect_err("record exceeds retained-byte limit");
    assert!(error.to_string().contains("RetainedBytes"), "{error}");
    crate::test_support::with_service_context(|ctx| {
        let mut namespace = cadmpeg_ir::NativeNamespace::default();
        namespace
            .set_arena(ctx, arena_name, std::slice::from_ref(&record))
            .expect("store the native arena");
    });
}
use crate::test_support::test_object_graph::{catalog_stream, value_block_stream};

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
fn untagged_value_opcodes_and_terminators_remain_distinct() {
    assert_eq!(
        tokenize(&[0xe6, 0xe7, 0xe8, 0xe9, 0xfe]),
        vec![
            ValueField::Opcode {
                code: 0xe6,
                offset: 0,
            },
            ValueField::Opcode {
                code: 0xe7,
                offset: 1,
            },
            ValueField::Opcode {
                code: 0xe8,
                offset: 2,
            },
            ValueField::Opcode {
                code: 0xe9,
                offset: 3,
            },
            ValueField::Terminator { offset: 4 },
        ]
    );
}

#[test]
fn value_block_parser_reads_length_to_terminator_boundary() {
    let payload = [0x81, 0x83, 0x32, 4, 0, 0, 0, 0x83, 0x82];
    let mut bytes = value_block_stream(&payload);
    bytes.extend(catalog_stream(&[
        "CATCatalogManager",
        "catalogManager",
        "catalogLinks",
        "",
        "Sketch",
    ]));

    let blocks = parse(&bytes);
    assert_eq!(blocks.len(), 1);
    assert_eq!(blocks[0].pos, 0);
    assert_eq!(blocks[0].declared_len(), 15);
    assert_eq!(blocks[0].total_len(), 16);
    assert_eq!(blocks[0].payload, payload);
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
