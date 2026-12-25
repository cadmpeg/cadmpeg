// SPDX-License-Identifier: Apache-2.0
//! STEP external-document dependency tests.

#![allow(clippy::default_trait_access)]

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::InspectOptions;
use cadmpeg_ir::codec::Codec;

use crate::test_support::exchange::decode_inline;
use crate::test_support::exchange::decode_source;
use crate::StepCodec;

/// The attributes of the `name` entry of the container inventory of `bytes`.
#[track_caller]
fn inventory(bytes: &[u8], name: &str) -> BTreeMap<String, String> {
    StepCodec::default()
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .expect("inspect STEP source")
        .entries
        .into_iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} inventory"))
        .attributes
}

#[test]
pub(crate) fn decode_reports_data_section_external_dependencies() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_external_documents.p21");
    let result = decode_source(bytes);

    assert!(result.report().notes.contains(
        &"external document SPEC-42 (Interface control drawing) from supplier vault".into()
    ));
    assert!(result
        .report()
        .notes
        .contains(&"external source https://example.invalid/library item fastener-table".into()));

    let dependencies = inventory(bytes, "EXTERNAL_DEPENDENCIES");
    assert_eq!(dependencies["dependency_count"], "2");
}

#[test]
fn standalone_relative_uri_is_retained_without_filesystem_resolution() {
    let bytes = include_bytes!("../../parse/tests/data/er01_standalone_relative_uri.p21");
    let result = decode_source(bytes);

    assert!(result
        .report()
        .notes
        .contains(&"external reference #10 -> parts/child.p21#target".into()));
    assert!(result
        .report()
        .notes
        .contains(&"external document doc-id (doc-name) from parts/document.p21#target".into()));

    let references = inventory(bytes, "REFERENCE");
    assert_eq!(
        references["external_uris"],
        "parts/child.p21#target,#local_target"
    );
}

#[test]
fn resource_schemes_and_uuid_references_require_external_access() {
    let bytes = include_bytes!("../../parse/tests/data/er02_resource_access_witness.p21");
    let result = decode_source(bytes);

    for note in [
        "external reference #10 -> https://example.invalid/part.p21#shape",
        "external reference #11 -> file:///definitely/not/a/real/part.p21#shape",
        "external reference #12 -> urn:uuid:123e4567-e89b-12d3-a456-426614174000#shape",
        "external reference #13 -> #123e4567-e89b-12d3-a456-426614174000",
    ] {
        assert!(
            result.report().notes.contains(&note.into()),
            "missing {note}"
        );
    }

    let references = inventory(bytes, "REFERENCE");
    assert_eq!(
        references["external_uris"],
        "https://example.invalid/part.p21#shape,file:///definitely/not/a/real/part.p21#shape,urn:uuid:123e4567-e89b-12d3-a456-426614174000#shape,#123e4567-e89b-12d3-a456-426614174000"
    );
}

#[test]
fn resource_metadata_and_uri_spellings_do_not_create_cache_identity() {
    let bytes = include_bytes!("tests/data/er04_cache_identity.p21");
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(bytes, crate::parse::parse_inner)
            .expect("parse cache witness");
    assert!(diagnostics.is_empty());
    let population = exchange
        .header()
        .iter()
        .find(|record| record.name == "SCHEMA_POPULATION")
        .expect("schema population header");
    let crate::parse::Value::List(entries) = &population.parameters[0] else {
        panic!("schema population entries");
    };
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0],
        crate::parse::Value::List(Box::new([
            crate::parse::Value::String(b"https://example.invalid/model.p21".to_vec().into()),
            crate::parse::Value::String(b"2026-08-16T00:00:00".to_vec().into()),
            crate::parse::Value::Omitted,
        ]))
    );
    assert_eq!(
        entries[1],
        crate::parse::Value::List(Box::new([
            crate::parse::Value::String(b"https://example.invalid/model.p21".to_vec().into()),
            crate::parse::Value::String(b"2026-08-17T00:00:00".to_vec().into()),
            crate::parse::Value::Omitted,
        ]))
    );

    let result = decode_source(bytes);
    assert!(result
        .report()
        .notes
        .contains(&"external reference #10 -> https://example.invalid/model.p21#shape".into()));
    assert!(result
        .report()
        .notes
        .contains(&"external reference #11 -> https://example.invalid/./model.p21#shape".into()));
    let source = result.ir().source.as_ref().expect("STEP source metadata");
    assert!(!source
        .attributes
        .keys()
        .any(|key| key.as_str().contains("cache")));

    let references = inventory(bytes, "REFERENCE");
    assert_eq!(
        references["external_uris"],
        "https://example.invalid/model.p21#shape,https://example.invalid/./model.p21#shape"
    );
}

#[test]
fn signed_resource_digest_and_timestamp_are_retained_without_cache_identity() {
    let bytes = include_bytes!("tests/data/er04_cache_identity_signed.p21");
    let signed_resource = include_bytes!("../../signature/tests/data/sg04_openssl_detached.p21");
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(bytes, crate::parse::parse_inner)
            .expect("parse signed cache witness");
    assert!(diagnostics.is_empty());
    let signed_exchange =
        crate::test_support::with_service_context(signed_resource, crate::parse::parse_inner)
            .expect("parse signed resource")
            .0;
    assert_eq!(signed_exchange.signatures().len(), 1);

    let population = exchange
        .header()
        .iter()
        .find(|record| record.name == "SCHEMA_POPULATION")
        .expect("signed schema population header");
    let crate::parse::Value::List(entries) = &population.parameters[0] else {
        panic!("signed schema population entries");
    };
    assert_eq!(entries.len(), 2);
    for (entry, (address, timestamp)) in entries.iter().zip([
        ("signature/sg04_openssl_detached.p21", "2026-08-16T00:00:00"),
        (
            "signature/./sg04_openssl_detached.p21",
            "2026-08-17T00:00:00",
        ),
    ]) {
        assert_eq!(
            entry,
            &crate::parse::Value::List(Box::new([
                crate::parse::Value::String(address.as_bytes().to_vec().into()),
                crate::parse::Value::String(timestamp.as_bytes().to_vec().into()),
                crate::parse::Value::String(
                    b"PVXS8diN1zTOTu9AEL6T+aJH7u5ckF7wVCROqLXlIDA="
                        .to_vec()
                        .into(),
                ),
            ]))
        );
    }

    let result = decode_source(bytes);
    let source = result.ir().source.as_ref().expect("STEP source metadata");
    assert!(!source
        .attributes
        .keys()
        .any(|key| key.as_str().contains("cache")));
    assert!(result
        .report()
        .notes
        .iter()
        .all(|note| !note.starts_with("external resource")));
}

#[test]
fn complex_document_dependency_records_use_inherited_fields() {
    let result = decode_inline(
        "#1=DOCUMENT_TYPE('digital');
#2=(DOCUMENT('SPEC-42','Interface control drawing','',#1) DOCUMENT_FILE());
#3=(APPLIED_DOCUMENT_REFERENCE() DOCUMENT_REFERENCE(#2,'supplier vault'));",
    );

    assert!(result.report().notes.contains(
        &"external document SPEC-42 (Interface control drawing) from supplier vault".into()
    ));
    assert!(!result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| {
            record.id.as_str() == "step:data:document#2"
                || record.id.as_str() == "step:data:document_file#2"
                || record.id.as_str() == "step:data:applied_document_reference#3"
                || record.id.as_str() == "step:data:document_reference#3"
        }));
}
