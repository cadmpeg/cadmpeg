// SPDX-License-Identifier: Apache-2.0
//! Unit and integration tests for `cadmpeg-codec-kompas`.

use std::io::Cursor;

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;

use crate::loss::KompasLossCode;
use crate::test_support::{
    foreign_3dxml_zip, foreign_alibre_cfb, foreign_dwf_zip, foreign_fcstd_zip, foreign_generic_cfb,
    foreign_generic_zip, foreign_inventor_cfb, foreign_ironcad_cfb, foreign_nwd_cfb,
    foreign_office_word_cfb, foreign_ooxml_zip, foreign_revit_cfb, foreign_scdoc_zip,
    foreign_solidedge_cfb, foreign_solidworks_cfb, synthetic_a3d_zip, synthetic_cdw_zip,
    synthetic_legacy_ole2_assembly, synthetic_legacy_ole2_drawing, synthetic_m3d_zip,
    synthetic_m3d_zip_corrupt_meta_info, synthetic_m3d_zip_deflated_utf16, M3D_META_INFO_XML,
    M3D_META_PRODUCT_INFO_XML,
};
use crate::KompasCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    KompasCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn decode_err(bytes: &[u8]) -> DecodeFailure {
    KompasCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect_err("decode must fail")
}

fn inspect_default(bytes: &[u8]) -> Result<cadmpeg_ir::ContainerSummary, CodecError> {
    KompasCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default())
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = KompasCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn assert_valid_neutral(ir: &cadmpeg_ir::CadIr) {
    let report = validate_neutral(ir).expect("validate neutral");
    assert!(
        report.findings.is_empty(),
        "CADIR v11 validation findings: {:?}",
        report.findings
    );
}

#[test]
fn modern_m3d_zip_part_detects_inspects_and_decodes_valid_cadir() {
    let bytes = synthetic_m3d_zip();
    assert_eq!(confidence(&KompasCodec, &bytes), Confidence::High);
    assert_eq!(detect_whole(&bytes), Confidence::High);

    let summary = inspect_default(&bytes).expect("inspect m3d zip");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "kompas:m3d-zip");
    assert_eq!(
        primary.declared().get("version").map(String::as_str),
        Some("V22.0.5")
    );
    assert_eq!(summary.entries.len(), 4);

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:m3d-zip"
    );
    assert_eq!(
        source.attributes.get("kompas.title").map(String::as_str),
        Some("Flange Housing")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.designation")
            .map(String::as_str),
        Some("ASCN.711141.001")
    );
    assert_eq!(
        source.attributes.get("kompas.author").map(String::as_str),
        Some("A. Petrov")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.organization")
            .map(String::as_str),
        Some("Example Mechanical Bureau")
    );
    assert_eq!(
        source.attributes.get("kompas.material").map(String::as_str),
        Some("Steel 45 GOST 1050-2013")
    );
    assert_eq!(
        source.attributes.get("kompas.mass").map(String::as_str),
        Some("2.45 kg")
    );
    assert_eq!(
        source.attributes.get("kompas.density").map(String::as_str),
        Some("7850 kg/m3")
    );
    assert_eq!(
        source.attributes.get("kompas.version").map(String::as_str),
        Some("V22.0.5")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.c3d_markers")
            .map(String::as_str),
        Some("C3D,Math3D,MbSolid")
    );

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::C3dGeometryDecodePending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::FeatureTreeDecodePending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::SketchesDecodePending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::PreviewDecodePending.matches(note)));
}

#[test]
fn deflated_utf16_cyrillic_m3d_zip_decodes_cleanly() {
    let bytes = synthetic_m3d_zip_deflated_utf16();
    assert_eq!(confidence(&KompasCodec, &bytes), Confidence::High);
    assert_eq!(detect_whole(&bytes), Confidence::High);

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:m3d-zip"
    );
    assert_eq!(
        source.attributes.get("kompas.title").map(String::as_str),
        Some("Вал приводной")
    );
    assert_eq!(
        source.attributes.get("kompas.material").map(String::as_str),
        Some("Сталь 40Х")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.c3d_stream_count")
            .map(String::as_str),
        Some("1")
    );
}

#[test]
fn modern_a3d_zip_assembly_emits_external_references_and_losses() {
    let bytes = synthetic_a3d_zip();
    assert_eq!(confidence(&KompasCodec, &bytes), Confidence::High);
    assert_eq!(detect_whole(&bytes), Confidence::High);

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:a3d-zip"
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.external_reference_count")
            .map(String::as_str),
        Some("3")
    );

    let external_paths: Vec<&str> = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .filter_map(|def| match &def.storage {
            Storage::External(doc) => doc.path.as_ref().map(NonBlankString::as_str),
            Storage::Embedded | Storage::File { .. } => None,
        })
        .collect();
    assert_eq!(
        external_paths,
        vec![
            "parts/flange_housing.m3d",
            "parts\\drive_shaft.m3d",
            "sub/bearing_unit.a3d",
        ]
    );
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::ExternalReferencesUnresolved.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::C3dGeometryDecodePending.matches(note)));
}

#[test]
fn modern_cdw_zip_drawing_emits_sheets_source_ref_and_drawing_losses() {
    let bytes = synthetic_cdw_zip();
    assert_eq!(confidence(&KompasCodec, &bytes), Confidence::High);
    assert_eq!(detect_whole(&bytes), Confidence::High);

    let summary = inspect_default(&bytes).expect("inspect cdw zip");
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "kompas:cdw-zip"
    );

    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:cdw-zip"
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.sheet_count")
            .map(String::as_str),
        Some("2")
    );
    // 2 Sheet entries + 1 DrawingSet entry
    assert_eq!(decoded.ir().model.drawings.len(), 3);
    assert!(decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .any(|def| matches!(
            &def.storage,
            Storage::External(doc)
                if doc.path.as_ref().map(NonBlankString::as_str)
                    == Some("models/flange_housing.m3d")
        )));
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::DrawingViewsDecodePending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::DrawingAnnotationsDecodePending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::ExternalReferencesUnresolved.matches(note)));
}

#[test]
fn legacy_ole2_assembly_and_drawing_decode_metadata_and_external_refs() {
    let asm_bytes = synthetic_legacy_ole2_assembly();
    assert_eq!(confidence(&KompasCodec, &asm_bytes), Confidence::High);
    assert_eq!(detect_whole(&asm_bytes), Confidence::High);

    let summary = inspect_default(&asm_bytes).expect("inspect ole2 assembly");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "kompas:ole2"
    );

    let decoded = decode_with_depth(&asm_bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());

    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:ole2"
    );
    assert_eq!(
        source.attributes.get("kompas.title").map(String::as_str),
        Some("Legacy Pump Assembly")
    );
    assert_eq!(
        source.attributes.get("kompas.author").map(String::as_str),
        Some("I. Ivanov")
    );
    assert_eq!(
        source.attributes.get("kompas.version").map(String::as_str),
        Some("V16.1")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.designation")
            .map(String::as_str),
        Some("ASCN.400001.000")
    );
    assert_eq!(
        source.attributes.get("kompas.material").map(String::as_str),
        Some("Alloy 6061")
    );
    assert_eq!(
        source
            .attributes
            .get("kompas.external_reference_count")
            .map(String::as_str),
        Some("2")
    );
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::ExternalReferencesUnresolved.matches(note)));
    assert!(losses
        .iter()
        .any(|note| KompasLossCode::C3dGeometryDecodePending.matches(note)));

    let drw_bytes = synthetic_legacy_ole2_drawing();
    assert_eq!(confidence(&KompasCodec, &drw_bytes), Confidence::High);
    assert_eq!(detect_whole(&drw_bytes), Confidence::High);
    let drw_decoded = decode_with_depth(&drw_bytes, DecodeDepth::Design);
    assert_valid_neutral(drw_decoded.ir());
    let drw_source = drw_decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        drw_source.dialect().expect("dialect").dialect().as_str(),
        "kompas:ole2"
    );
    assert_eq!(
        drw_source
            .attributes
            .get("kompas.document_kind")
            .map(String::as_str),
        Some("drawing")
    );
    assert!(drw_decoded
        .report()
        .losses
        .iter()
        .any(|note| KompasLossCode::DrawingViewsDecodePending.matches(note)));
}

#[test]
fn container_only_depth_skips_manifest_and_pending_losses() {
    let bytes = synthetic_m3d_zip();
    let decoded = decode_with_depth(&bytes, DecodeDepth::Container);
    assert_valid_neutral(decoded.ir());
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialect().expect("dialect").dialect().as_str(),
        "kompas:m3d-zip"
    );
    assert!(!source.attributes.contains_key("kompas.material"));
    assert!(decoded.report().losses.is_empty());
}

#[test]
fn corrupt_meta_info_records_manifest_loss_but_keeps_meta_product_info() {
    let bytes = synthetic_m3d_zip_corrupt_meta_info();
    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_neutral(decoded.ir());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| KompasLossCode::ManifestUnreadable.matches(note)));
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("kompas.title").map(String::as_str),
        Some("Flange Housing")
    );
}

#[test]
fn zip_package_and_member_disambiguation_rejects_foreign_formats() {
    assert!(KompasCodec.is_package(&["MetaInfo", "MetaProductInfo", "Model"]));
    assert!(KompasCodec.is_package(&["MetaInfo", "Graphic"]));
    assert!(KompasCodec.is_package(&["MetaProductInfo"]));

    // Reject foreign ZIP packages
    assert!(!KompasCodec.is_package(&["manifest.xml", "com.autodesk.dwf.eModel_01/model.w3d"]));
    assert!(!KompasCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(!KompasCodec.is_package(&["Document.xml", "GuiDocument.xml"]));
    assert!(!KompasCodec.is_package(&["[Content_Types].xml", "SpaceClaim/document.xml"]));
    assert!(!KompasCodec.is_package(&["[Content_Types].xml", "_rels/.rels", "word/document.xml"]));
    assert!(!KompasCodec.is_package(&["FusionAssetName[Active]/Breps.BlobParts/body.smbh"]));
    assert!(!KompasCodec.is_package(&["model.pvs", "model.ol"]));
    assert!(!KompasCodec.is_package(&["metadata.json", "body.x_b"]));
    assert!(!KompasCodec.is_package(&["MetaInfo"])); // bare MetaInfo without companion
    assert!(!KompasCodec.is_package(&["readme.txt"]));

    // Member content probes
    assert!(KompasCodec.is_package_member("MetaProductInfo", Some(M3D_META_PRODUCT_INFO_XML)));
    assert!(KompasCodec.is_package_member("MetaInfo", Some(M3D_META_INFO_XML)));
    assert!(!KompasCodec.is_package_member("MetaInfo", Some(b"<MetaInfo><foo/></MetaInfo>")));
    assert!(!KompasCodec.is_package_member(
        "MetaProductInfo",
        Some(b"<Manifest xmlns=\"http://www.3ds.com/xsd/3DXML\"/>")
    ));
    assert!(!KompasCodec.is_package_member("MetaProductInfo", None));

    // Whole-file ZIP disambiguation rejects all foreign archives
    for (name, bytes) in [
        ("dwf", foreign_dwf_zip()),
        ("3dxml", foreign_3dxml_zip()),
        ("fcstd", foreign_fcstd_zip()),
        ("scdoc", foreign_scdoc_zip()),
        ("ooxml", foreign_ooxml_zip()),
        ("generic", foreign_generic_zip()),
    ] {
        assert_eq!(
            detect_whole(&bytes),
            Confidence::No,
            "detect_whole must reject foreign ZIP `{name}`"
        );
        assert!(
            matches!(
                decode_err(&bytes),
                DecodeFailure::Codec(CodecError::WrongFormat(_))
            ),
            "decode must refuse foreign ZIP `{name}`"
        );
    }
}

#[test]
fn ole2_disambiguation_rejects_foreign_cad_and_office_containers() {
    for (name, bytes) in [
        ("solidworks", foreign_solidworks_cfb()),
        ("inventor", foreign_inventor_cfb()),
        ("alibre", foreign_alibre_cfb()),
        ("ironcad", foreign_ironcad_cfb()),
        ("solidedge", foreign_solidedge_cfb()),
        ("revit", foreign_revit_cfb()),
        ("nwd", foreign_nwd_cfb()),
        ("word", foreign_office_word_cfb()),
        ("generic_cfb", foreign_generic_cfb()),
    ] {
        assert_eq!(
            confidence(&KompasCodec, &bytes),
            Confidence::No,
            "detect must reject foreign OLE2 `{name}`"
        );
        assert_eq!(
            detect_whole(&bytes),
            Confidence::No,
            "detect_whole must reject foreign OLE2 `{name}`"
        );
        assert!(
            matches!(
                decode_err(&bytes),
                DecodeFailure::Codec(CodecError::WrongFormat(_))
            ),
            "decode must refuse foreign OLE2 `{name}`"
        );
    }

    assert_eq!(
        confidence(&KompasCodec, b"not a kompas file"),
        Confidence::No
    );
    assert!(matches!(
        decode_err(b"not a kompas file"),
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn a_stream_with_a_damaged_chain_is_given_up_once() {
    let mut bytes = crate::test_support::synthetic_legacy_ole2_assembly();
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "\u{5}SummaryInformation");
    let decoded = KompasCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("the other streams decode");
    let losses = &decoded.report().losses;
    let given_up = losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .count();
    assert_eq!(given_up, 1, "{losses:?}");
    assert!(losses
        .iter()
        .all(|loss| loss.code.local_code() != "container.noncanonical"));
}

#[test]
fn isolates_part_limit_on_zip_manifest_and_survives_truncation() {
    use cadmpeg_core::decode::LimitScope;

    let zip_bytes = synthetic_m3d_zip_deflated_utf16();
    let mut part_opts = DecodeOptions::default();
    part_opts.policy.limits.max_decompressed_bytes_per_expand = 16;
    let decoded = KompasCodec
        .decode(&mut std::io::Cursor::new(&zip_bytes), &part_opts)
        .expect("per-expand refusal on XML manifest must not abort KOMPAS ZIP");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| KompasLossCode::ManifestUnreadable.matches(l)));

    let len = zip_bytes.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = KompasCodec.inspect(
            &mut std::io::Cursor::new(&zip_bytes[..cut]),
            &InspectOptions::default(),
        );
        // discarded-value: panic-freedom sweep over truncated prefixes
        let _ = KompasCodec.decode(
            &mut std::io::Cursor::new(&zip_bytes[..cut]),
            &DecodeOptions::default(),
        );
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = KompasCodec
        .decode(&mut std::io::Cursor::new(&zip_bytes), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
