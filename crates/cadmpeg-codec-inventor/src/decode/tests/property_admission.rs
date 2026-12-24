// SPDX-License-Identifier: Apache-2.0

use cadmpeg_container::property_set::value::{StoredText, Value};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use crate::container::InventorContainer;
use crate::decode::Decoded;
use crate::decode::{decode_container, known_property_set_fmtid};
use crate::property_set::{
    Property, PropertySection, PropertySetDescriptor, PropertySetState, PropertySetStream,
    PropertyValue,
};
use crate::test_support::test_fixtures::primary_envelope_fixture;

/// Decodes the primary envelope fixture with one parsed property set that
/// holds one `section`.
fn decode_with_property_section(
    path: &str,
    version: u16,
    clsid: [u8; 16],
    section: PropertySection<'_>,
) -> Decoded {
    let bytes = primary_envelope_fixture();
    let arena = DecodeArena::new();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
        .expect("fixture context");
    let mut container = InventorContainer::open(&ctx, root).expect("fixture container");
    container.property_sets.push(PropertySetDescriptor {
        stream: container.rse.segments[0].pair.metadata,
        path: path.into(),
        state: PropertySetState::Parsed(PropertySetStream {
            version,
            system_identifier: 0,
            clsid,
            sections: vec![Some(section)],
        }),
    });
    decode_container(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::InventorCodec),
        root,
        &container,
    )
    .expect("property projection")
}

#[test]
fn parsed_property_records_are_projected() {
    let decoded = decode_with_property_section(
        "test-property-set",
        1,
        [1; 16],
        PropertySection {
            fmtid: [2; 16],
            code_page: None,
            offsets_ordered: true,
            code_page_assumed: false,
            dictionary_entries: 0,
            properties: vec![Property {
                id: 2,
                name: Some("Name".into()),
                value: PropertyValue::Typed {
                    type_code: 31,
                    value: Value::Text(StoredText {
                        view: View::over_retained(b"V\0a\0l\0u\0e\0\0\0"),
                        code_page: 1200,
                    }),
                },
                scalar: Some("Value".into()),
                raw: View::over_retained(b"raw"),
            }],
        },
    );
    let namespace = decoded
        .ir
        .native
        .namespace_any("inventor")
        .expect("native namespace");
    assert_eq!(
        namespace
            .arena_as::<serde_json::Value>("property_sets")
            .expect("set arena")
            .len(),
        1
    );
    assert_eq!(
        namespace
            .arena_as::<serde_json::Value>("property_sections")
            .expect("section arena")
            .len(),
        1
    );
    assert_eq!(
        namespace
            .arena_as::<serde_json::Value>("properties")
            .expect("value arena")
            .len(),
        1
    );
}

#[test]
fn assumed_property_code_page_emits_a_loss() {
    let decoded = decode_with_property_section(
        "synthetic-property-set",
        0,
        [0; 16],
        PropertySection {
            fmtid: [0; 16],
            code_page: None,
            offsets_ordered: true,
            code_page_assumed: true,
            dictionary_entries: 0,
            properties: vec![Property {
                id: 7,
                name: None,
                value: PropertyValue::Typed {
                    type_code: 30,
                    value: Value::Text(StoredText {
                        view: View::over_retained(b"synthetic\0"),
                        code_page: 1252,
                    }),
                },
                scalar: Some("synthetic".into()),
                raw: View::over_retained(b"synthetic"),
            }],
        },
    );
    assert!(decoded
        .body
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::InventorLossCode::PropertySetCodePageAssumed.kind()));
}

#[test]
fn a_title_with_a_control_character_is_an_attribute_without_it_and_a_loss() {
    let decoded = decode_with_property_section(
        "\u{5}summary",
        0,
        [0; 16],
        PropertySection {
            fmtid: known_property_set_fmtid("Inventor Summary Information").expect("summary fmtid"),
            code_page: Some(1200),
            offsets_ordered: true,
            code_page_assumed: false,
            dictionary_entries: 0,
            properties: vec![Property {
                id: 2,
                name: None,
                value: PropertyValue::Typed {
                    type_code: 31,
                    value: Value::Text(StoredText {
                        view: View::over_retained(b"A\0\x01\0B\0\0\0"),
                        code_page: 1200,
                    }),
                },
                scalar: Some("A\u{1}B".into()),
                raw: View::over_retained(b"raw"),
            }],
        },
    );
    let source = decoded.ir.source.as_ref().expect("source metadata");
    assert_eq!(
        source.attributes.get("title").map(String::as_str),
        Some("AB")
    );
    assert!(decoded
        .body
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::InventorLossCode::HeaderControlsOmitted.kind()));
}
