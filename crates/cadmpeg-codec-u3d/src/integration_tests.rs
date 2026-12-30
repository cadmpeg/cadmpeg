// SPDX-License-Identifier: Apache-2.0
//! Integration tests covering standalone U3D and 3D PDF detection, inspection,
//! bounded decoding, resource-cap refusals, and every `U3dLossCode` emission
//! path.

use std::io::Cursor;

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, ResourceLimits,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::U3dLossCode;
use crate::test_support::{
    build_2d_pdf, build_3d_pdf_annotation, build_3d_pdf_embedded_file, build_3d_pdf_prc_only,
    build_minimal_u3d, build_u3d_file, build_u3d_with_compressed_and_pending_blocks,
    build_u3d_with_uncompressed_triangle,
};
use crate::U3dCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = U3dCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_standalone_u3d_and_3d_pdf_while_rejecting_2d_and_prc_pdfs() {
    let u3d = build_minimal_u3d(false, Some(0.001));
    assert_eq!(detect_bytes(&u3d), Confidence::High);
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&u3d, false)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_annotation(&u3d, true)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&build_3d_pdf_embedded_file(&u3d)),
        Confidence::High
    );
    assert_eq!(detect_bytes(&build_2d_pdf()), Confidence::No);
    assert_eq!(detect_bytes(&build_3d_pdf_prc_only()), Confidence::No);
    assert_eq!(detect_bytes(b"not a u3d or pdf"), Confidence::No);
}

#[test]
fn inspects_and_decodes_uncompressed_u3d_scene_and_mesh() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let summary = U3dCodec
        .inspect(&mut Cursor::new(&u3d), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.format(), "u3d");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "u3d:stream"
    );
    assert!(summary.entries.iter().any(|e| e.name == "file-header"));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name.ends_with("/modifier-chain")));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name.ends_with("/clod-base-mesh-continuation")));

    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds");
    assert!(
        outcome.report().losses.is_empty(),
        "{:?}",
        outcome.report().losses
    );
    let source = outcome
        .ir()
        .source
        .as_ref()
        .expect("source metadata present");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "u3d:stream"
    );
    assert_eq!(
        source.attributes.get("u3d.meta.Title").map(String::as_str),
        Some("TriangleTest")
    );
    assert_eq!(
        source
            .attributes
            .get("u3d.units_scaling_factor")
            .map(String::as_str),
        Some("0.001")
    );
    assert_eq!(outcome.ir().model.product_definitions.len(), 3);
    assert_eq!(outcome.ir().model.occurrences.len(), 2);
    assert_eq!(outcome.ir().model.tessellations.len(), 1);
    let tess = &outcome.ir().model.tessellations[0];
    assert_eq!(tess.vertex_count(), 3);
    assert_eq!(tess.triangle_count(), 1);
}

#[test]
fn decodes_uncompressed_u3d_without_defined_units_with_units_unspecified_loss() {
    let u3d = build_u3d_with_uncompressed_triangle(None);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds");
    assert_eq!(outcome.ir().model.tessellations.len(), 1);
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|note| U3dLossCode::UnitsUnspecified.matches(note)));
}

#[test]
fn inspects_and_decodes_3d_pdf_with_raw_and_flate_u3d_streams() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    for compressed in [false, true] {
        let pdf = build_3d_pdf_annotation(&u3d, compressed);
        let summary = U3dCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect("inspect succeeds");
        assert_eq!(summary.format(), "u3d");
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            "u3d:pdf-3d"
        );
        assert!(summary.losses.is_empty(), "{:?}", summary.losses);
        assert!(summary
            .entries
            .iter()
            .any(|e| e.name.starts_with("u3d-stream[0]")));

        let outcome = U3dCodec
            .decode(&mut Cursor::new(&pdf), &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(
            outcome.report().losses.is_empty(),
            "{:?}",
            outcome.report().losses
        );
        let source = outcome
            .ir()
            .source
            .as_ref()
            .expect("source metadata present");
        assert_eq!(
            source.dialects().unwrap().primary().dialect().as_str(),
            "u3d:pdf-3d"
        );
        assert_eq!(
            source.attributes.get("u3d.pdf_version").map(String::as_str),
            Some("1.7")
        );
        assert_eq!(
            source
                .attributes
                .get("u3d.pdf_embedding")
                .map(String::as_str),
            Some("3d-annotation")
        );
        assert_eq!(outcome.ir().model.tessellations.len(), 1);
    }
}

#[test]
fn emits_typed_losses_for_compressed_progressive_point_line_shading_modifier_and_extension_blocks()
{
    let u3d = build_u3d_with_compressed_and_pending_blocks();
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &DecodeOptions::default())
        .expect("decode succeeds with explicit losses");
    let losses = &outcome.report().losses;
    for expected in [
        U3dLossCode::CompressedContinuationPending,
        U3dLossCode::ProgressiveContinuationPending,
        U3dLossCode::PointSetPending,
        U3dLossCode::LineSetPending,
        U3dLossCode::ShadingResourcesPending,
        U3dLossCode::UnsupportedModifier,
        U3dLossCode::UnsupportedBlock,
    ] {
        assert!(
            losses.iter().any(|note| expected.matches(note)),
            "missing expected loss {expected:?} in {losses:?}"
        );
    }
}

#[test]
fn forced_open_of_2d_and_prc_only_pdf_returns_wrong_format() {
    for pdf in [build_2d_pdf(), build_3d_pdf_prc_only()] {
        let error = U3dCodec
            .inspect(&mut Cursor::new(&pdf), &InspectOptions::default())
            .expect_err("non-U3D PDF must be refused");
        assert!(matches!(error, CodecError::WrongFormat(_)), "{error}");
    }
}

#[test]
fn emits_unsupported_filter_and_unreadable_stream_losses_for_broken_3d_pdfs() {
    let unsupported_filter_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /U3D /Filter /ASCII85Decode /Length 4 >>\nstream\nU3D\0\nendstream\nendobj\n%%EOF\n";
    let outcome = U3dCodec
        .decode(
            &mut Cursor::new(unsupported_filter_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken filter emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfStreamFilterUnsupported.matches(n)));

    let broken_flate_pdf = b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /U3D /Filter /FlateDecode /Length 6 >>\nstream\n\x78\x9c\xff\xff\xff\xff\nendstream\nendobj\n%%EOF\n";
    let outcome = U3dCodec
        .decode(
            &mut Cursor::new(broken_flate_pdf),
            &DecodeOptions::default(),
        )
        .expect("broken flate emits loss instead of panicking");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PdfStreamUnreadable.matches(n)));
}

#[test]
fn emits_metadata_unreadable_and_block_unreadable_losses_on_truncated_sections() {
    // Header metadata claims 99 pairs in 4 bytes.
    let bad_meta = build_u3d_file(0, None, &99_u32.to_le_bytes(), &[], &[]);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&bad_meta), &DecodeOptions::default())
        .expect("corrupt header metadata emits MetadataUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::MetadataUnreadable.matches(n)));

    // Truncated trailing block header.
    let mut truncated = build_minimal_u3d(false, None);
    let new_len = u64::try_from(truncated.len() + 4).unwrap();
    truncated[24..32].copy_from_slice(&new_len.to_le_bytes());
    truncated.extend_from_slice(&[0x14, 0xff, 0xff, 0xff]);
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&truncated), &DecodeOptions::default())
        .expect("truncated trailing block emits BlockUnreadable");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::BlockUnreadable.matches(n)));
}

#[test]
fn container_depth_omits_model_pending_losses() {
    let u3d = build_u3d_with_compressed_and_pending_blocks();
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let outcome = U3dCodec
        .decode(&mut Cursor::new(&u3d), &options)
        .expect("container decode succeeds");
    assert!(outcome.ir().model.tessellations.is_empty());
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::CompressedContinuationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| U3dLossCode::PointSetPending.matches(n)));
}

#[test]
fn tight_input_limit_refuses_with_resource_limit() {
    let u3d = build_u3d_with_uncompressed_triangle(Some(0.001));
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_input_bytes: 24,
                ..ResourceLimits::desktop()
            },
        },
        ..DecodeOptions::default()
    };
    let error = U3dCodec
        .decode(&mut Cursor::new(&u3d), &options)
        .expect_err("input over cap must refuse");
    assert!(
        matches!(error, DecodeFailure::Codec(CodecError::ResourceLimit(_))),
        "{error}"
    );
}
