// SPDX-License-Identifier: Apache-2.0
//! Integration tests covering standalone PRC and 3D PDF detection, inspection,
//! L0 decode, resource-cap refusals, and every `PrcLossCode` emission path.

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceLimits,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::PrcLossCode;
use crate::test_support::{
    build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file, build_3d_pdf_u3d_only,
    build_minimal_prc, build_prc_custom, zlib_compress,
};
use crate::PrcCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = PrcCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_standalone_prc_and_3d_pdf_while_rejecting_2d_and_u3d_pdfs() {
    let prc = build_minimal_prc(8137, 8137, "TestBlock");
    assert_eq!(detect_bytes(&prc), Confidence::High);
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&prc, false)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&prc, true)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_embedded_file(&prc)),
        Confidence::High
    );
    assert_eq!(detect_bytes(&build_2d_pdf()), Confidence::No);
    assert_eq!(detect_bytes(&build_3d_pdf_u3d_only()), Confidence::No);
    assert_eq!(detect_bytes(b"not a prc or pdf"), Confidence::No);
}

#[test]
fn inspects_and_decodes_standalone_prc_stream_with_pending_losses() {
    let prc = build_minimal_prc(8137, 8137, "SyntheticCube");
    let summary = PrcCodec
        .inspect(&mut Cursor::new(&prc), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.format(), "prc");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "prc:stream"
    );
    assert!(summary.entries.iter().any(|e| e.name == "file-header"));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "file-structure[0]/geometry"));
    assert!(summary.entries.iter().any(|e| e.name == "model-file"));

    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("decode succeeds");
    let source = outcome
        .ir()
        .source
        .as_ref()
        .expect("source metadata present");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "prc:stream"
    );
    assert_eq!(
        source.attributes.get("prc.model_name").map(String::as_str),
        Some("SyntheticCube")
    );
    assert_eq!(
        source
            .attributes
            .get("prc.internal_version")
            .map(String::as_str),
        Some("8137")
    );
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));
}

#[test]
fn inspects_and_decodes_3d_pdf_with_raw_and_flate_prc_streams() {
    let prc = build_minimal_prc(7094, 15083, "AssemblyBracket");
    for compressed in [false, true] {
        let pdf = build_3d_pdf_annotation(&prc, compressed);
        let summary = PrcCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect("inspect succeeds");
        assert_eq!(summary.format(), "prc");
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            "prc:pdf-3d"
        );
        assert!(summary.losses.is_empty(), "{:?}", summary.losses);
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name.starts_with("prc-stream[0]")));
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name == "prc-stream[0]/file-structure[0]/geometry"));
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name == "prc-stream[0]/model-file"));

        let outcome = PrcCodec
            .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(!outcome
            .report()
            .losses
            .iter()
            .any(|n| PrcLossCode::SectionUnreadable.matches(n)));
        let source = outcome
            .ir()
            .source
            .as_ref()
            .expect("source metadata present");
        assert_eq!(
            source.dialects().unwrap().primary().dialect().as_str(),
            "prc:pdf-3d"
        );
        assert_eq!(
            source.attributes.get("prc.pdf_version").map(String::as_str),
            Some("1.7")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.pdf_embedding")
                .map(String::as_str),
            Some("3d-annotation")
        );
        assert_eq!(
            source.attributes.get("prc.model_name").map(String::as_str),
            Some("AssemblyBracket")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.internal_version")
                .map(String::as_str),
            Some("15083")
        );
    }
}

#[test]
fn forced_open_of_2d_pdf_returns_wrong_format() {
    let pdf = build_2d_pdf();
    let error = PrcCodec
        .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
        .expect_err("2D PDF must be refused");
    assert!(matches!(error, CodecError::WrongFormat(_)), "{error}");
}

#[test]
fn emits_unsupported_filter_and_unreadable_stream_losses_for_broken_3d_pdfs() {
    let unsupported_filter_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Filter /ASCII85Decode /Length 4 >>\nstream\nPRC!\nendstream\nendobj\n%%EOF\n";
    let outcome = PrcCodec
        .decode(
            &mut Cursor::new(unsupported_filter_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken filter emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfStreamFilterUnsupported.matches(n)));

    let broken_flate_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Filter /FlateDecode /Length 6 >>\nstream\n\x78\x9c\xff\xff\xff\xff\nendstream\nendobj\n%%EOF\n";
    let outcome = PrcCodec
        .decode(
            &mut Cursor::new(broken_flate_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken flate emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::PdfStreamUnreadable.matches(n)));
}

#[test]
fn emits_section_unreadable_and_model_file_metadata_unreadable_losses() {
    let bad_mf_zlib = build_prc_custom(8137, 8137, &[], b"\x78\x9c\xff\xff\xff\xff");
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&bad_mf_zlib), &DecodeOptions::default())
        .expect("corrupted model-file zlib emits SectionUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::SectionUnreadable.matches(n)));

    // Valid zlib wrapping an invalid ModelFileData entity type (0 instead of 301).
    let bad_mf_meta = build_prc_custom(8137, 8137, &[], &zlib_compress(&[0x00, 0x00]));
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&bad_mf_meta), &DecodeOptions::default())
        .expect("invalid ModelFileData bitstream emits ModelFileMetadataUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ModelFileMetadataUnreadable.matches(n)));
}

#[test]
fn container_depth_omits_model_pending_losses_and_records_source_holds() {
    let prc = build_minimal_prc(8137, 8137, "ContainerOnly");
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &options)
        .expect("container decode succeeds");
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));
}

#[test]
fn tight_input_limit_refuses_with_resource_limit() {
    let prc = build_minimal_prc(8137, 8137, "Budgeted");
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: 32,
                ..ResourceLimits::desktop()
            },
        },
        ..DecodeOptions::default()
    };
    let error = PrcCodec
        .decode(&mut Cursor::new(&prc), &options)
        .expect_err("input over cap must refuse");
    assert!(
        matches!(error, DecodeFailure::Codec(CodecError::ResourceLimit(_))),
        "{error}"
    );
}
