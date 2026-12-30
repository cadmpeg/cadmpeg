// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `RvtCodec` detection, inspection, decode, and loss emission.

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::RvtLossCode;
use crate::test_support::{
    build_basic_file_info_v14, build_cfb, build_cfb_noncanonical_chain, build_revit_preview_stream,
    minimal_png, synthetic_family_rfa, synthetic_project_rvt, CfbNode,
};
use crate::RvtCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &DecodePolicy::default(),
    )
    .expect("context");
    RvtCodec.detect(&ctx, root).expect("detect")
}

fn decode_bytes(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    RvtCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

#[test]
fn detects_project_and_family_and_rejects_non_revit_containers() {
    assert_eq!(detect_bytes(&synthetic_project_rvt()), Confidence::High);
    assert_eq!(detect_bytes(&synthetic_family_rfa()), Confidence::High);
    assert_eq!(detect_bytes(b"not a compound file"), Confidence::No);
    assert_eq!(
        detect_bytes(&cadmpeg_test_support::compound::compound_fixture()),
        Confidence::No
    );

    // CFB holding only BasicFileInfo without any Revit companion stream is rejected.
    let solo = build_cfb(&[CfbNode::stream("BasicFileInfo", b"abc")]);
    assert_eq!(detect_bytes(&solo), Confidence::No);
    let err = RvtCodec
        .inspect(&mut Cursor::new(&solo), &InspectOptions::default())
        .expect_err("forced inspect rejects non-Revit CFB");
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_project_and_family_dialects_and_entry_roles() {
    let project = synthetic_project_rvt();
    let summary = RvtCodec
        .inspect(&mut Cursor::new(&project), &InspectOptions::default())
        .expect("project inspect");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "rvt:project"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "BasicFileInfo" && e.role == ContainerRole::Metadata));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "RevitPreview4.0" && e.role == ContainerRole::PreviewImage));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "TransmissionData" && e.role == ContainerRole::ExternalReferences));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "Partitions/0" && e.role == ContainerRole::ModelData));

    let family = synthetic_family_rfa();
    let family_summary = RvtCodec
        .inspect(&mut Cursor::new(&family), &InspectOptions::default())
        .expect("family inspect");
    assert_eq!(
        family_summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "rvt:family"
    );
}

#[test]
fn decodes_project_metadata_preview_and_pending_losses() {
    let project = synthetic_project_rvt();
    let decoded = decode_bytes(&project, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "rvt:project"
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.document_kind")
            .map(String::as_str),
        Some("project")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.format_version")
            .map(String::as_str),
        Some("2023")
    );
    assert_eq!(
        source.attributes.get("rvt.title").map(String::as_str),
        Some("Sample Building")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.project_name")
            .map(String::as_str),
        Some("Sample Project")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.preview_width")
            .map(String::as_str),
        Some("128")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.external_reference_count")
            .map(String::as_str),
        Some("1")
    );

    // Embedded PNG preview asset attached and neutral validation passes.
    assert_eq!(decoded.ir().model.assets.len(), 1);
    let asset = &decoded.ir().model.assets[0];
    assert_eq!(
        asset
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/png")
    );
    assert!(matches!(asset.content, AssetContent::Embedded { .. }));
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );

    // Truthful pending losses emitted for global tables, partitions, and references.
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::GlobalTablesPending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PartitionsPending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::ExternalReferencesPending.matches(note)));
}

#[test]
fn decodes_family_metadata_and_respects_container_depth() {
    let family = synthetic_family_rfa();
    let decoded = decode_bytes(&family, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "rvt:family"
    );
    assert_eq!(
        source.attributes.get("rvt.category").map(String::as_str),
        Some("Furniture")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.family_variation_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|note| RvtLossCode::ExternalReferencesPending.matches(note)));

    // Container-only depth skips preview and pending model losses.
    let container_only = decode_bytes(&family, DecodeDepth::Container);
    assert!(container_only.ir().model.assets.is_empty());
    assert!(container_only.report().losses.is_empty());
}

#[test]
fn emits_unreadable_losses_for_every_malformed_metadata_and_preview_stream() {
    let malformed = build_cfb(&[
        CfbNode::stream("BasicFileInfo", &[0x01, 0x00, 0x00, 0x00, 0xff]),
        CfbNode::stream("RevitPreview4.0", b"not-a-revit-preview"),
        CfbNode::stream("TransmissionData", &[0x09, 0x00, 0x00, 0x00, 0x00]),
        CfbNode::stream("ProjectInformation", b"not-a-zip"),
    ]);
    let decoded = decode_bytes(&malformed, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::BasicFileInfoUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PartAtomUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::TransmissionDataUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PreviewUnreadable.matches(note)));
    assert!(decoded.ir().model.assets.is_empty());
}

#[test]
fn emits_container_noncanonical_loss_for_unterminated_stream_chain() {
    let bfi = build_basic_file_info_v14(
        "2023",
        "20220503_1030(x64)",
        "sample.rvt",
        "ENU",
        "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        "1",
        "Autodesk Revit",
        "RevitApplication",
    );
    let preview = build_revit_preview_stream(&minimal_png(16, 16));
    let big_partition = vec![0x09_u8; 4096];
    let noncanonical = build_cfb_noncanonical_chain(&[
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &big_partition)]),
    ]);
    let decoded = decode_bytes(&noncanonical, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| RvtLossCode::ContainerNoncanonical.matches(note)));
}
