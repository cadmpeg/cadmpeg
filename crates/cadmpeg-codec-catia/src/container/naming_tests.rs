// SPDX-License-Identifier: Apache-2.0
//! Document-name blocks, external references, and the declaration frame.

#![allow(clippy::doc_markdown)]

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_ir::codec::Codec;

use super::summarize;
use crate::test_support::test_container::{external_reference_segment, outer_body_catpart};
use crate::CatiaCodec;

#[test]
fn storage_property_parser_enumerates_external_catia_documents() {
    let mut bytes = external_reference_segment("Support.CATPart");
    bytes.extend_from_slice(&external_reference_segment("Assembly.CATProduct"));
    bytes.extend_from_slice(&external_reference_segment("notes.txt"));
    let references = super::external_references(&bytes);
    assert_eq!(references.len(), 2);
    assert_eq!(references[0].target, "Support.CATPart");
    assert_eq!(references[1].target, "Assembly.CATProduct");

    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, outer_body_catpart(&bytes))
    })
    .expect("scan the container");
    let summary = crate::test_support::with_service_context(|ctx| summarize(ctx, &scan))
        .expect("summarize the inspection");
    assert_eq!(
        summary
            .entries
            .iter()
            .filter(|entry| entry.role == ContainerRole::ExternalReference)
            .map(|entry| entry.name.as_str())
            .collect::<Vec<_>>(),
        ["Support.CATPart", "Assembly.CATProduct"]
    );

    let native = crate::native::CatiaNative::decode(&bytes);
    assert_eq!(native.external_references.len(), 2);
    assert_eq!(native.external_references[0].target, "Support.CATPart");
    assert_eq!(
        native.external_references[0].segment,
        native.finjpl_segments[0].id
    );
    assert_eq!(
        native.external_references[1].segment,
        native.finjpl_segments[1].id
    );
    for reference in &native.external_references {
        let segment = native
            .finjpl_segments
            .iter()
            .find(|segment| segment.id == reference.segment)
            .expect("external-reference segment");
        assert!(reference.byte_offset >= segment.byte_offset);
        assert!(reference.byte_offset < segment.byte_offset + segment.byte_len);
    }
}

#[test]
fn zero_identifier_block_is_the_document_name() {
    use crate::test_support::test_container::{
        document_identity_segment, null_pointer_storage_segment, preamble_identity_catpart,
    };

    let own = document_identity_segment("Bracket.CATPart");
    assert!(super::external_references(&own).is_empty());
    assert_eq!(
        super::document_name(&own).as_deref(),
        Some("Bracket.CATPart")
    );

    let mut two = document_identity_segment("A.CATPart");
    two.extend_from_slice(&document_identity_segment("B.CATProduct"));
    assert!(super::document_name(&two).is_none());
    assert!(super::external_references(&two).is_empty());

    let empty = document_identity_segment("");
    assert!(super::document_name(&empty).is_none());
    assert!(super::external_references(&empty).is_empty());

    let null_pointer = null_pointer_storage_segment("Orphan.CATPart");
    assert!(super::document_name(&null_pointer).is_none());
    assert!(super::external_references(&null_pointer).is_empty());

    let external = external_reference_segment("Support.CATPart");
    assert_eq!(super::external_references(&external).len(), 1);
    assert!(super::document_name(&external).is_none());

    let scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, outer_body_catpart(&own))
    })
    .expect("scan the container");
    assert_eq!(scan.document_name.as_deref(), Some("Bracket.CATPart"));
    let matched = crate::dialect::classify(&scan).expect("classify");
    let source = crate::assemble::source_meta(&scan, &matched, &mut Vec::new()).expect("source");
    assert_eq!(
        source
            .attributes
            .iter()
            .find(|(key, _)| key.as_str() == "document_name")
            .map(|(_, value)| value.as_str()),
        Some("Bracket.CATPart")
    );
    assert!(source
        .attributes
        .keys()
        .all(|key| !key.as_str().starts_with("external_reference_")));
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(outer_body_catpart(&own)),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode");
    assert!(decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .any(|definition| {
            definition.is_root() && definition.source_name.as_deref() == Some("Bracket.CATPart")
        }));

    let preamble = preamble_identity_catpart("Preamble.CATPart");
    let preamble_scan = crate::test_support::with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, preamble)
    })
    .expect("scan a preamble identity");
    assert_eq!(
        preamble_scan.document_name.as_deref(),
        Some("Preamble.CATPart")
    );
    assert!(preamble_scan.external_references.is_empty());
}

#[test]
fn declaration_frame_admits_three_tables_and_rejects_a_bad_name_unit() {
    use crate::test_support::test_container::framed_container_declaration;

    let mut data = framed_container_declaration(
        [0x01, 0x00, 0x03, 0x00],
        1,
        "CATPrtCont",
        "CATFeatCont",
        [1, 2, 3, 4],
    );
    data.extend(framed_container_declaration(
        [0x01, 0x00, 0x04, 0x00],
        1,
        "CGMGeom",
        "CATFeatCont",
        [5, 6, 7, 8],
    ));
    data.extend(framed_container_declaration(
        [0x01, 0x00, 0x05, 0x00],
        1,
        "AppliCont",
        "CATFeatCont",
        [9, 10, 11, 12],
    ));
    let unpublished = super::parse_outer_container_declarations(&data, |_| None);
    assert!(unpublished.has_declarations);
    assert_eq!(unpublished.declared_classes, ["CATPrtCont"]);
    assert!(unpublished.resolved.is_empty());

    let bound = super::parse_outer_container_declarations(&data, |name| Some(name.to_owned()));
    assert_eq!(bound.resolved.len(), 3);
    assert_eq!(
        bound.declared_classes,
        ["CATPrtCont", "CGMGeom", "AppliCont"]
    );

    let mut bad_units = framed_container_declaration(
        [0x01, 0x00, 0x04, 0x00],
        1,
        "CGMGeom",
        "CATFeatCont",
        [5, 6, 7, 8],
    );
    bad_units[36] = bad_units[36].wrapping_add(1);
    let rejected =
        super::parse_outer_container_declarations(&bad_units, |_| Some("content".to_owned()));
    assert!(!rejected.has_declarations);
    assert!(rejected.resolved.is_empty());

    let foreign = framed_container_declaration(
        [0x01, 0x00, 0x02, 0x00],
        1,
        "CGMGeom",
        "CATFeatCont",
        [5, 6, 7, 8],
    );
    let foreign =
        super::parse_outer_container_declarations(&foreign, |_| Some("content".to_owned()));
    assert!(!foreign.has_declarations);
}
