// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`DwfCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry};

use crate::loss::DwfLossCode;
use crate::test_support::{
    corrupt_central_directory_v6_archive, dwf_v6_prefixed_archive, dwf_v6_unprefixed_archive,
    dwfx_opc_archive, DWFX_CONTENT_TYPES_XML, DWFX_MANIFEST_XML, DWFX_RELS_XML,
    EMODEL_DESCRIPTOR_XML, LEGACY_DWF_STREAM, V6_MANIFEST_XML, W2D_STREAM, W3D_HSF_STREAM,
};
use crate::DwfCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    DwfCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = DwfCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

#[test]
fn detects_all_three_dwf_dialects_at_high_confidence() {
    assert_eq!(confidence(&DwfCodec, LEGACY_DWF_STREAM), Confidence::High);
    assert_eq!(detect_whole(LEGACY_DWF_STREAM), Confidence::High);

    let prefixed = dwf_v6_prefixed_archive();
    assert_eq!(confidence(&DwfCodec, &prefixed), Confidence::High);
    assert_eq!(detect_whole(&prefixed), Confidence::High);

    let unprefixed = dwf_v6_unprefixed_archive();
    assert_eq!(confidence(&DwfCodec, &unprefixed), Confidence::High);
    assert_eq!(detect_whole(&unprefixed), Confidence::High);

    let dwfx = dwfx_opc_archive();
    assert_eq!(confidence(&DwfCodec, &dwfx), Confidence::High);
    assert_eq!(detect_whole(&dwfx), Confidence::High);

    // Unprefixed v6 archive where manifest.xml is the second member still resolves High.
    let second_member = stored_archive(&[
        ("readme.txt", b"first"),
        ("manifest.xml", V6_MANIFEST_XML),
        ("com.autodesk.dwf.ePlot_01/sheet.w2d", W2D_STREAM),
    ]);
    assert_eq!(confidence(&DwfCodec, &second_member), Confidence::High);
    assert_eq!(detect_whole(&second_member), Confidence::High);
}

#[test]
fn zip_disambiguation_rejects_foreign_packages_and_ooxml() {
    let foreign_archives: &[(&str, Vec<u8>)] = &[
        (
            "3dxml",
            stored_archive(&[
                (
                    "Manifest.xml",
                    br#"<?xml version="1.0"?><Manifest xsi:noNamespaceSchemaLocation="Manifest.xsd"><Root>Part.3dxml</Root></Manifest>"#,
                ),
                (
                    "Part.3dxml",
                    br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"/>"#,
                ),
            ]),
        ),
        (
            "f3d",
            stored_archive(&[(
                "FusionAssetName[Active]/Breps.BlobParts/body.smbh",
                b"acis-blob",
            )]),
        ),
        (
            "fcstd",
            stored_archive(&[("Document.xml", b"<Document/>"), ("GuiDocument.xml", b"<Gui/>")]),
        ),
        (
            "shapr3d",
            stored_archive(&[("metadata.json", b"{}"), ("body.x_b", b"parasolid")]),
        ),
        (
            "scdoc",
            stored_archive(&[
                (
                    "[Content_Types].xml",
                    br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
                ),
                ("SpaceClaim/document.xml", br#"<Document xmlns="urn:core"/>"#),
            ]),
        ),
        (
            "pvz",
            stored_archive(&[("model.pvs", b"PV-PVS0304\0"), ("model.ol", b"DIV-OL09BL\0")]),
        ),
        (
            "ooxml_docx",
            stored_archive(&[
                (
                    "[Content_Types].xml",
                    br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
                ),
                ("word/document.xml", b"<w:document/>"),
            ]),
        ),
        (
            "plain_xps",
            stored_archive(&[
                (
                    "[Content_Types].xml",
                    br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="fdseq" ContentType="application/vnd.ms-package.xps-fixeddocumentsequence+xml"/></Types>"#,
                ),
                (
                    "_rels/.rels",
                    br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.microsoft.com/xps/2005/06/fixedrepresentation" Target="/FixedDocumentSequence.fdseq"/></Relationships>"#,
                ),
                ("FixedDocumentSequence.fdseq", b"<FixedDocumentSequence/>"),
            ]),
        ),
        (
            "generic_zip",
            stored_archive(&[("readme.txt", b"plain archive")]),
        ),
    ];

    for (label, bytes) in foreign_archives {
        assert_eq!(
            confidence(&DwfCodec, bytes),
            Confidence::Low,
            "prefix confidence for foreign ZIP {label}"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "whole-input confidence for foreign ZIP {label}"
        );
        let inspect_err = DwfCodec
            .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
            .expect_err("foreign ZIP inspect refused");
        assert!(
            matches!(inspect_err, CodecError::WrongFormat(_)),
            "foreign ZIP {label} inspect must be WrongFormat"
        );
    }

    assert_eq!(confidence(&DwfCodec, b"not a dwf"), Confidence::No);
    assert_eq!(detect_whole(b"not a dwf"), Confidence::No);
}

#[test]
fn package_and_member_hooks_distinguish_dwf_from_foreign_zips() {
    assert!(DwfCodec.is_package(&["manifest.xml", "com.autodesk.dwf.ePlot_01/descriptor.xml",]));
    assert!(DwfCodec.is_package(&[
        "[Content_Types].xml",
        "_rels/.rels",
        "dwf/documents/doc1/manifest.xml",
        "FixedDocumentSequence.fdseq",
    ]));
    assert!(DwfCodec.is_package(&["com.autodesk.dwf.eModel_01/model.w3d"]));

    // Must not claim 3DXML, OOXML, SCDOC, plain XPS, FCStd, F3D, PVZ, Shapr3D, or generic ZIP.
    assert!(!DwfCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(!DwfCodec.is_package(&["[Content_Types].xml", "_rels/.rels", "word/document.xml"]));
    assert!(!DwfCodec.is_package(&[
        "[Content_Types].xml",
        "_rels/.rels",
        "SpaceClaim/document.xml",
    ]));
    assert!(!DwfCodec.is_package(&[
        "[Content_Types].xml",
        "_rels/.rels",
        "FixedDocumentSequence.fdseq",
    ]));
    assert!(!DwfCodec.is_package(&["Document.xml", "GuiDocument.xml"]));
    assert!(!DwfCodec.is_package(&["FusionAssetName[Active]/Breps.BlobParts/body.smbh"]));
    assert!(!DwfCodec.is_package(&["model.pvs", "model.ol"]));
    assert!(!DwfCodec.is_package(&["metadata.json", "body.x_b"]));
    assert!(!DwfCodec.is_package(&["readme.txt"]));

    // Member content checks.
    assert!(DwfCodec.is_package_member("manifest.xml", Some(V6_MANIFEST_XML)));
    assert!(DwfCodec.is_package_member("dwf/documents/doc1/manifest.xml", Some(DWFX_MANIFEST_XML)));
    assert!(DwfCodec.is_package_member("_rels/.rels", Some(DWFX_RELS_XML)));
    assert!(DwfCodec.is_package_member("[Content_Types].xml", Some(DWFX_CONTENT_TYPES_XML)));
    assert!(DwfCodec.is_package_member(
        "com.autodesk.dwf.eModel_01/descriptor.xml",
        Some(EMODEL_DESCRIPTOR_XML),
    ));
    assert!(
        DwfCodec.is_package_member("com.autodesk.dwf.eModel_01/model.w3d", Some(W3D_HSF_STREAM))
    );
    assert!(DwfCodec.is_package_member("com.autodesk.dwf.ePlot_01/sheet.w2d", Some(W2D_STREAM)));

    assert!(!DwfCodec.is_package_member(
        "Manifest.xml",
        Some(b"<?xml version=\"1.0\"?><Manifest><Root>Part.3dxml</Root></Manifest>"),
    ));
    assert!(!DwfCodec.is_package_member("_rels/.rels", Some(b"<Relationships/>")));
    assert!(!DwfCodec.is_package_member("[Content_Types].xml", Some(b"<Types/>")));
    assert!(!DwfCodec.is_package_member("manifest.xml", None));
}

#[test]
fn inspects_and_decodes_legacy_dwf_stream() {
    let summary = DwfCodec
        .inspect(
            &mut Cursor::new(LEGACY_DWF_STREAM),
            &InspectOptions::default(),
        )
        .expect("inspect legacy dwf");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "dwf:legacy");
    assert_eq!(
        primary.declared().get("version").map(String::as_str),
        Some("00.55")
    );
    assert_eq!(
        primary.declared().get("units").map(String::as_str),
        Some("millimeters")
    );

    let container_only = decode_with_depth(LEGACY_DWF_STREAM, DecodeDepth::Container);
    assert!(container_only.report().losses.is_empty());

    let decoded = decode_with_depth(LEGACY_DWF_STREAM, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("dwf.format_version")
            .map(String::as_str),
        Some("00.55")
    );
    assert_eq!(
        source.attributes.get("dwf.title").map(String::as_str),
        Some("Legacy Floor Plan")
    );
    assert_eq!(
        source.attributes.get("dwf.author").map(String::as_str),
        Some("Ada Lovelace")
    );
    assert_eq!(
        source.attributes.get("dwf.units").map(String::as_str),
        Some("millimeters")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.legacy_end_of_dwf")
            .map(String::as_str),
        Some("true")
    );
    assert!(
        decoded.report().losses.is_empty(),
        "expected legacy ASCII W2D stream to decode cleanly, got {:?}",
        decoded.report().losses
    );
    assert!(!decoded.ir().geometry.bodies.is_empty());
    assert!(!decoded.ir().design.sketches.is_empty());
}

#[test]
fn inspects_and_decodes_prefixed_dwf_v6_archive() {
    let bytes = dwf_v6_prefixed_archive();
    let summary = DwfCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect v6");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "dwf:v6");
    assert_eq!(
        primary.declared().get("header_version").map(String::as_str),
        Some("06.00")
    );
    assert_eq!(
        primary
            .declared()
            .get("manifest_version")
            .map(String::as_str),
        Some("6.0")
    );

    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.role)
    };
    assert_eq!(role_of("manifest.xml"), Some(ContainerRole::Manifest));
    assert_eq!(
        role_of("com.autodesk.dwf.eModel_01/descriptor.xml"),
        Some(ContainerRole::Metadata)
    );
    assert_eq!(
        role_of("com.autodesk.dwf.eModel_01/model.w3d"),
        Some(ContainerRole::ModelData)
    );
    assert_eq!(
        role_of("com.autodesk.dwf.ePlot_01/sheet.w2d"),
        Some(ContainerRole::ModelData)
    );
    assert_eq!(
        role_of("com.autodesk.dwf.eModel_01/thumbnail.png"),
        Some(ContainerRole::PreviewImage)
    );
    assert_eq!(
        role_of("com.autodesk.dwf.eModel_01/objectDefinition.xml"),
        Some(ContainerRole::Properties)
    );

    let container_only = decode_with_depth(&bytes, DecodeDepth::Container);
    assert!(container_only.report().losses.is_empty());

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("dwf.author").map(String::as_str),
        Some("Grace Hopper")
    );
    assert_eq!(
        source.attributes.get("dwf.title").map(String::as_str),
        Some("Bracket Assembly")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.source_product")
            .map(String::as_str),
        Some("Synthetic CAD")
    );
    assert_eq!(
        source.attributes.get("dwf.creator").map(String::as_str),
        Some("Synthetic Publisher")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.section_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.emodel_section_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.eplot_section_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source.attributes.get("dwf.units").map(String::as_str),
        Some("inches,millimeters")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.w3d_hsf_stream_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.w3d_hsf_versions")
            .map(String::as_str),
        Some("10.00")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.w2d_versions")
            .map(String::as_str),
        Some("W2D 06.00")
    );

    let losses = &decoded.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)),
        "expected W2D header/viewport/end stream to decode cleanly"
    );
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::W3dGeometryDecodePending.matches(loss)));
    assert!(
        !losses
            .iter()
            .any(|loss| DwfLossCode::ObjectDataDecodePending.matches(loss)),
        "expected empty ObjectDefinition XML to decode cleanly"
    );
    assert!(
        !losses
            .iter()
            .any(|loss| DwfLossCode::ThumbnailDecodePending.matches(loss)),
        "expected valid PNG magic thumbnail to embed cleanly"
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
}

#[test]
fn inspects_and_decodes_dwfx_opc_archive() {
    let bytes = dwfx_opc_archive();
    let summary = DwfCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect dwfx");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "dwf:dwfx");
    assert_eq!(
        primary
            .declared()
            .get("manifest_version")
            .map(String::as_str),
        Some("6.01")
    );

    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.role)
    };
    assert_eq!(
        role_of("[Content_Types].xml"),
        Some(ContainerRole::Manifest)
    );
    assert_eq!(role_of("_rels/.rels"), Some(ContainerRole::Manifest));
    assert_eq!(
        role_of("docProps/core.xml"),
        Some(ContainerRole::Properties)
    );
    assert_eq!(
        role_of("FixedDocumentSequence.fdseq"),
        Some(ContainerRole::Document)
    );
    assert_eq!(
        role_of("Documents/1/Pages/1.fpage"),
        Some(ContainerRole::Document)
    );
    assert_eq!(
        role_of("dwf/documents/doc1/manifest.xml"),
        Some(ContainerRole::Manifest)
    );
    assert_eq!(
        role_of("dwf/documents/doc1/sections/sec_3d/model.w3d"),
        Some(ContainerRole::ModelData)
    );

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("dwf.title").map(String::as_str),
        Some("DWFx Valve Housing")
    );
    assert_eq!(
        source.attributes.get("dwf.author").map(String::as_str),
        Some("Katherine Johnson")
    );
    assert_eq!(
        source.attributes.get("dwf.units").map(String::as_str),
        Some("millimeters")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.w3d_hsf_versions")
            .map(String::as_str),
        Some("16.10")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.xps_page_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("dwf.xps_fixed_document_sequence")
            .map(String::as_str),
        Some("/FixedDocumentSequence.fdseq")
    );

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::W3dGeometryDecodePending.matches(loss)));
    assert!(
        !losses
            .iter()
            .any(|loss| DwfLossCode::XpsGeometryDecodePending.matches(loss)),
        "expected empty XPS FixedPage to decode cleanly"
    );
}

#[test]
fn recovers_corrupt_central_directory_with_and_without_v6_prefix() {
    for with_prefix in [false, true] {
        let bytes = corrupt_central_directory_v6_archive(with_prefix);
        let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| DwfLossCode::ContainerNoncanonical.matches(loss)),
            "with_prefix={with_prefix}"
        );
    }
}

#[test]
fn reports_unreadable_manifest_and_descriptor_xml() {
    let bad_manifest = archive(&[
        RawEntry::stored("manifest.xml", b"<dwf:Manifest><dwf:Sections>"),
        RawEntry::stored(
            "com.autodesk.dwf.ePlot_01/descriptor.xml",
            b"<ePlot:Section><ePlot:Paper>",
        ),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/sheet.w2d", W2D_STREAM),
    ]);
    let decoded = decode_with_depth(&bad_manifest, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::ManifestUnreadable.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::DescriptorUnreadable.matches(loss)));
}

#[test]
fn refuses_wrong_format_inputs() {
    for bad in [
        b"not a dwf file".as_slice(),
        b"(DWF V06.00)not-a-zip".as_slice(),
        &stored_archive(&[("readme.txt", b"no dwf markers")]),
    ] {
        let inspect_err = DwfCodec
            .inspect(&mut Cursor::new(bad), &InspectOptions::default())
            .expect_err("wrong format inspect refused");
        assert!(matches!(
            inspect_err,
            CodecError::WrongFormat(_) | CodecError::Malformed(_)
        ));

        let decode_err = DwfCodec
            .decode(&mut Cursor::new(bad), &DecodeOptions::default())
            .expect_err("wrong format decode refused");
        assert!(matches!(
            decode_err,
            DecodeFailure::Codec(CodecError::WrongFormat(_) | CodecError::Malformed(_))
        ));
    }
}

#[test]
fn truncated_prefixes_never_panic_and_part_expand_cap_preserves_dwf_archive() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_test_support::zip_fixture::deflate_stored_block;

    let deflated_w2d = deflate_stored_block(W2D_STREAM);
    let dwf = archive(&[
        RawEntry::stored("manifest.xml", b"<dwf:Manifest version=\"6.0\"/>"),
        RawEntry::compressed(
            "com.autodesk.dwf.ePlot_01/sheet.w2d",
            8,
            &deflated_w2d,
            W2D_STREAM,
        ),
    ]);
    for len in [0usize, 1, 8, 16, dwf.len() / 2, dwf.len() - 1] {
        let slice = dwf.get(..len).unwrap_or(&dwf);
        let _ = DwfCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = DwfCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 8;
    let decoded = DwfCodec
        .decode(
            &mut Cursor::new(&dwf),
            &DecodeOptions {
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap on W2D member must not abort DWF decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = DwfCodec
        .decode(
            &mut Cursor::new(&dwf),
            &DecodeOptions {
                policy: session_policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("zero max_input_bytes must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
