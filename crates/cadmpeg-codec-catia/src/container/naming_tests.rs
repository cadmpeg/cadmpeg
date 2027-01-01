// SPDX-License-Identifier: Apache-2.0
//! Document-name blocks, external references, and the declaration frame.

#![allow(clippy::doc_markdown)]

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_ir::codec::Codec;

use crate::summary::summarize;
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
        crate::families::scan::FamilyScan::read(ctx, outer_body_catpart(&bytes))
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
    assert_eq!(super::document_name(&two).as_deref(), Some("A.CATPart"));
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
        crate::families::scan::FamilyScan::read(ctx, outer_body_catpart(&own))
    })
    .expect("scan the container");
    assert_eq!(scan.document_name.as_deref(), Some("Bracket.CATPart"));
    let matched = crate::dialect::classify(&scan, scan.variant).expect("classify");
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
fn multiple_document_identity_blocks_report_ambiguity() {
    use crate::test_support::test_container::document_identity_segment;

    let mut two = document_identity_segment("A.CATPart");
    two.extend_from_slice(&document_identity_segment("B.CATProduct"));
    let decoded = CatiaCodec
        .decode(
            &mut Cursor::new(outer_body_catpart(&two)),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("decode");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == crate::loss::CatiaLossCode::SourceDocumentNameAmbiguous.kind()),
        "{:?}",
        decoded.report().losses
    );
}

#[test]
fn document_identity_blocks_keep_the_first_stated_name() {
    use crate::test_support::test_container::document_identity_segment;

    let decode = |names: [&str; 2]| {
        let mut blocks = document_identity_segment(names[0]);
        blocks.extend_from_slice(&document_identity_segment(names[1]));
        CatiaCodec
            .decode(
                &mut Cursor::new(outer_body_catpart(&blocks)),
                &cadmpeg_ir::codec::DecodeOptions::default(),
            )
            .expect("decode")
    };
    let stated = |names| {
        let decoded = decode(names);
        let ambiguous = decoded.report().losses.iter().any(|loss| {
            loss.code == crate::loss::CatiaLossCode::SourceDocumentNameAmbiguous.kind()
        });
        let source = decoded.ir().source.as_ref().expect("source");
        (source.attributes.get("document_name").cloned(), ambiguous)
    };
    let first = Some("A.CATPart".to_owned());
    assert_eq!(stated(["A.CATPart", "B.CATProduct"]), (first.clone(), true));
    assert_eq!(stated(["A.CATPart", "A.CATPart"]), (first, false));
}
