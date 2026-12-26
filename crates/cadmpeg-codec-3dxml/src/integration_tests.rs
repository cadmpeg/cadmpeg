// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`ThreeDxmlCodec`].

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

use crate::loss::ThreeDxmlLossCode;
use crate::test_support::{
    corrupt_central_directory_archive, standard_archive, MINIMAL_IMAGE_XML, MINIMAL_MANIFEST,
    MINIMAL_MATERIAL_XML, MINIMAL_MODEL_XML, MINIMAL_REP_XML,
};
use crate::ThreeDxmlCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec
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
    let result = ThreeDxmlCodec
        .detect_whole(&ctx, whole)
        .expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

#[test]
fn detects_archive_confidence_tiers() {
    let signed = standard_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &signed), Confidence::High);
    assert_eq!(detect_whole(&signed), Confidence::High);

    // Manifest.xml as second member yields Medium on prefix, High on whole input.
    let second_member = stored_archive(&[
        ("Assembly.3dxml", MINIMAL_MODEL_XML),
        ("Manifest.xml", MINIMAL_MANIFEST),
    ]);
    assert_eq!(
        confidence(&ThreeDxmlCodec, &second_member),
        Confidence::Medium
    );
    assert_eq!(detect_whole(&second_member), Confidence::High);

    // Manifest.xml with unrecognized body yields Medium on prefix, No on whole input.
    let unsigned_manifest = stored_archive(&[("Manifest.xml", b"<Other/>")]);
    assert_eq!(
        confidence(&ThreeDxmlCodec, &unsigned_manifest),
        Confidence::Medium
    );
    assert_eq!(detect_whole(&unsigned_manifest), Confidence::No);

    // Markerless ZIP yields Low on prefix, No on whole input.
    let generic_zip = stored_archive(&[("readme.txt", b"hello")]);
    assert_eq!(confidence(&ThreeDxmlCodec, &generic_zip), Confidence::Low);
    assert_eq!(detect_whole(&generic_zip), Confidence::No);

    // Unrelated non-ZIP bytes yield No.
    assert_eq!(confidence(&ThreeDxmlCodec, b"not a 3dxml"), Confidence::No);
    assert_eq!(detect_whole(b"not a 3dxml"), Confidence::No);
}

#[test]
fn detects_standalone_xml_confidence_tiers() {
    assert_eq!(
        confidence(&ThreeDxmlCodec, MINIMAL_MODEL_XML),
        Confidence::High
    );
    assert_eq!(detect_whole(MINIMAL_MODEL_XML), Confidence::High);

    // UTF-8 BOM + comment prologue before Model_3dxml.
    let mut with_bom = b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- note -->\n".to_vec();
    with_bom.extend_from_slice(
        br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><Header/></Model_3dxml>"#,
    );
    assert_eq!(confidence(&ThreeDxmlCodec, &with_bom), Confidence::High);

    // Model_3dxml without namespace attribute yields Medium on prefix, High on whole valid XML.
    let no_ns = b"<Model_3dxml><Header><SchemaVersion>4.2</SchemaVersion></Header></Model_3dxml>";
    assert_eq!(confidence(&ThreeDxmlCodec, no_ns), Confidence::Medium);
    assert_eq!(detect_whole(no_ns), Confidence::High);

    // Unrelated XML yields No.
    assert_eq!(
        confidence(&ThreeDxmlCodec, b"<?xml version=\"1.0\"?><Document/>"),
        Confidence::No
    );
}

#[test]
fn package_member_hooks_recognize_manifest() {
    assert!(ThreeDxmlCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(ThreeDxmlCodec.is_package(&["manifest.xml"]));
    assert!(!ThreeDxmlCodec.is_package(&["nested/Manifest.xml"]));
    assert!(ThreeDxmlCodec.is_package_member("Manifest.xml", Some(MINIMAL_MANIFEST)));
    assert!(!ThreeDxmlCodec.is_package_member("Manifest.xml", Some(b"<Other/>")));
    assert!(!ThreeDxmlCodec.is_package_member("Part.3dxml", Some(MINIMAL_MANIFEST)));
}

#[test]
fn inspects_archive_roles_and_manifest_declarations() {
    let bytes = standard_archive();
    let summary = ThreeDxmlCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect archive");

    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:archive");
    assert_eq!(
        primary.declared().get("root_member").map(String::as_str),
        Some("Assembly.3dxml")
    );
    assert_eq!(
        primary.declared().get("manifest_date").map(String::as_str),
        Some("2026-01-15")
    );
    assert_eq!(
        primary
            .declared()
            .get("with_authoring_data")
            .map(String::as_str),
        Some("false")
    );

    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.role)
    };
    assert_eq!(role_of("Manifest.xml"), Some(ContainerRole::Manifest));
    assert_eq!(role_of("Assembly.3dxml"), Some(ContainerRole::Document));
    assert_eq!(role_of("Block.3DRep"), Some(ContainerRole::ModelData));
    assert_eq!(
        role_of("CATMaterialRef.3dxml"),
        Some(ContainerRole::Auxiliary)
    );
    assert_eq!(role_of("Preview2D.png"), Some(ContainerRole::PreviewImage));
    assert_eq!(role_of("texture.jpg"), Some(ContainerRole::Image));
    assert_eq!(
        role_of(".IntegrityCertificat"),
        Some(ContainerRole::Signature)
    );
    assert_eq!(role_of("Manifest.xsd"), Some(ContainerRole::Metadata));
    assert_eq!(role_of("subdir/"), Some(ContainerRole::Directory));
    assert_eq!(role_of("notes.txt"), Some(ContainerRole::Other));
    assert!(summary.losses.is_empty());
}

#[test]
fn inspects_standalone_xml_document() {
    let summary = ThreeDxmlCodec
        .inspect(
            &mut Cursor::new(MINIMAL_MODEL_XML),
            &InspectOptions::default(),
        )
        .expect("inspect standalone xml");

    assert_eq!(summary.container_kind, ContainerKind::Flat);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:xml");
    assert_eq!(
        primary.declared().get("schema_version").map(String::as_str),
        Some("4.3")
    );
    assert_eq!(
        primary.declared().get("generator").map(String::as_str),
        Some("Synthetic Exporter")
    );
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].role, ContainerRole::Document);
    assert!(summary.losses.is_empty());
}

#[test]
fn container_only_decode_skips_body_assembly_and_material_losses() {
    let bytes = standard_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Container);

    assert!(result.report().losses.is_empty());
    let source = result.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("3dxml.root_member")
            .map(String::as_str),
        Some("Assembly.3dxml")
    );
    assert!(!source.attributes.contains_key("3dxml.schema_version"));

    let xml_result = decode_with_depth(MINIMAL_MODEL_XML, DecodeDepth::Container);
    assert!(xml_result.report().losses.is_empty());
    assert_eq!(
        xml_result
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:xml"
    );
}

#[test]
fn design_decode_extracts_inventory_and_emits_pending_losses() {
    let bytes = standard_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Design);

    let source = result.ir().source.as_ref().expect("source meta");
    let primary = source.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:archive");
    assert_eq!(
        source
            .attributes
            .get("3dxml.schema_version")
            .map(String::as_str),
        Some("4.3")
    );
    assert_eq!(
        source.attributes.get("3dxml.title").map(String::as_str),
        Some("Test Assembly")
    );
    assert_eq!(
        source.attributes.get("3dxml.author").map(String::as_str),
        Some("fixture")
    );
    assert_eq!(
        source.attributes.get("3dxml.generator").map(String::as_str),
        Some("Synthetic Exporter")
    );
    assert_eq!(
        source.attributes.get("3dxml.created").map(String::as_str),
        Some("2026-01-15")
    );
    assert_eq!(
        source.attributes.get("3dxml.root_id").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.reference_3d_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.instance_3d_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.reference_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.instance_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.rep_formats")
            .map(String::as_str),
        Some("TESSELLATED=1")
    );

    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::BodyDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AssemblyDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
}

#[test]
fn resolves_root_member_case_insensitively() {
    let manifest = br#"<?xml version="1.0" encoding="utf-8"?><Manifest><Root>Assembly.3dxml</Root></Manifest>"#;
    let bytes = stored_archive(&[
        ("manifest.xml", manifest),
        ("assembly.3dxml", MINIMAL_MODEL_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    let source = result.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("3dxml.title").map(String::as_str),
        Some("Test Assembly")
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentMissing.matches(loss)));
}

#[test]
fn decodes_standalone_material_and_image_documents() {
    let mat_result = decode_with_depth(MINIMAL_MATERIAL_XML, DecodeDepth::Design);
    let mat_attrs = &mat_result.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        mat_attrs
            .get("3dxml.material_ref_count")
            .map(String::as_str),
        Some("1")
    );
    assert!(mat_result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));

    let img_result = decode_with_depth(MINIMAL_IMAGE_XML, DecodeDepth::Design);
    let img_attrs = &img_result.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        img_attrs.get("3dxml.rep_image_count").map(String::as_str),
        Some("1")
    );
    assert!(img_result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
}

#[test]
fn emits_container_noncanonical_on_recovered_zip_directory() {
    let bytes = corrupt_central_directory_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ContainerNoncanonical.matches(loss)));
}

#[test]
fn emits_manifest_unreadable_when_manifest_xml_is_malformed() {
    let bytes = stored_archive(&[
        ("Manifest.xml", b"<Manifest><Root>"),
        ("Assembly.3dxml", MINIMAL_MODEL_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ManifestUnreadable.matches(loss)));
}

#[test]
fn emits_root_document_missing_when_manifest_target_is_absent() {
    let bytes = stored_archive(&[("Manifest.xml", MINIMAL_MANIFEST)]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentMissing.matches(loss)));
}

#[test]
fn emits_root_document_unreadable_when_root_xml_is_malformed() {
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", b"<Model_3dxml><Header>"),
        RawEntry::stored("Block.3DRep", MINIMAL_REP_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentUnreadable.matches(loss)));
}

#[test]
fn refuses_wrong_format_inputs() {
    for bad in [
        b"not a 3dxml file".as_slice(),
        b"<?xml version=\"1.0\"?><OtherRoot/>".as_slice(),
        &stored_archive(&[("readme.txt", b"no manifest")]),
    ] {
        let inspect_err = ThreeDxmlCodec
            .inspect(&mut Cursor::new(bad), &InspectOptions::default())
            .expect_err("wrong format inspect refused");
        assert!(matches!(inspect_err, CodecError::WrongFormat(_)));

        let decode_err = ThreeDxmlCodec
            .decode(&mut Cursor::new(bad), &DecodeOptions::default())
            .expect_err("wrong format decode refused");
        assert!(matches!(
            decode_err,
            DecodeFailure::Codec(CodecError::WrongFormat(_))
        ));
    }
}
