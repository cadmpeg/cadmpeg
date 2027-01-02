// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`Zw3dCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::Zw3dLossCode;
use crate::test_support::{build_768_container, build_minimal_bmp, build_minimal_png};
use crate::Zw3dCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = Zw3dCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_zw3d_and_vx_headers_and_rejects_false_positives() {
    let z3 = build_768_container(*b"Z3", b"SYNTH_L2", b"SYNTH_L3", b"0000", b"CGAT DMAT");
    let vx = build_768_container(*b"VX", b"LEGACY", b"WINDOWSNT", b"0000", b"CGAT");
    let mut variant_with_marker = b"Z3********\n".to_vec();
    variant_with_marker.extend_from_slice(b"payload ZWSOFT PMIDMAT CGAT");
    let mut variant_stars_nl = vec![b'*'; 24];
    variant_stars_nl[0..2].copy_from_slice(b"Z3");
    variant_stars_nl.push(b'\n');

    assert_eq!(detect_bytes(&z3), Confidence::High);
    assert_eq!(detect_bytes(&vx), Confidence::High);
    assert_eq!(detect_bytes(&variant_with_marker), Confidence::High);
    assert_eq!(detect_bytes(&variant_stars_nl), Confidence::Medium);

    // Reject unrelated formats and short text snippets.
    assert_eq!(detect_bytes(b""), Confidence::No);
    assert_eq!(detect_bytes(b"Z3****** hello world"), Confidence::No);
    assert_eq!(
        detect_bytes(b"\x03\x00\x00\x00\x00\x00\x00\x00"),
        Confidence::No
    );
    assert_eq!(
        detect_bytes(b"VXDS\x00\x00\x00\x00\x00\x00"),
        Confidence::No
    );
    assert_eq!(detect_bytes(&vx[..400]), Confidence::No);
    let mut wrong_magic = z3.clone();
    wrong_magic[0..2].copy_from_slice(b"XX");
    assert_eq!(detect_bytes(&wrong_magic), Confidence::No);

    let err = Zw3dCodec
        .inspect(&mut Cursor::new(b"not zw3d"), &InspectOptions::default())
        .unwrap_err();
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_preamble_body_markers_and_embedded_previews() {
    let mut body = Vec::new();
    body.extend_from_slice(b"WINDOWSNT 0000 CGAT DMAT ZWSOFT PMIDMAT ");
    body.extend_from_slice(&build_minimal_png(16, 12));
    body.extend_from_slice(b" tail ");
    body.extend_from_slice(&build_minimal_bmp(4, 1));
    // Malformed signatures must be ignored.
    body.extend_from_slice(b" \x89PNG\r\n\x1a\nbad BM\x00\x00");

    let file = build_768_container(*b"Z3", b"HDR2", b"HDR3", b"HDR4", &body);
    let summary = Zw3dCodec
        .inspect(&mut Cursor::new(&file), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "zw3d:z3"
    );
    assert_eq!(summary.entries.len(), 4);
    assert_eq!(summary.entries[0].name, "preamble");
    assert_eq!(summary.entries[0].role, ContainerRole::Metadata);
    assert_eq!(
        summary.entries[0]
            .attributes
            .get("header_family")
            .map(String::as_str),
        Some("z3-768")
    );
    assert_eq!(summary.entries[1].name, "body");
    assert_eq!(summary.entries[1].role, ContainerRole::ModelData);
    assert_eq!(summary.entries[2].name, "preview-0.png");
    assert_eq!(summary.entries[2].role, ContainerRole::PreviewImage);
    assert_eq!(
        summary.entries[2]
            .attributes
            .get("width")
            .map(String::as_str),
        Some("16")
    );
    assert_eq!(summary.entries[3].name, "preview-1.bmp");
    assert_eq!(summary.entries[3].role, ContainerRole::PreviewImage);
}

#[test]
fn decodes_attributes_markers_and_pending_losses_deterministically() {
    let mut body = b"WINDOWSNT CGAT CGAT DMAT PMIDMAT ZWSOFT ".to_vec();
    body.extend_from_slice(&build_minimal_png(8, 8));
    let file = build_768_container(*b"Z3", b"META2", b"META3", b"META4", &body);

    let first = Zw3dCodec
        .decode(&mut Cursor::new(&file), &DecodeOptions::default())
        .unwrap();
    let second = Zw3dCodec
        .decode(&mut Cursor::new(&file), &DecodeOptions::default())
        .unwrap();
    assert_eq!(first.ir(), second.ir());

    let source = first.ir().source.as_ref().expect("source meta");
    let attr = |k: &str| source.attributes.get(k).map(String::as_str);
    assert_eq!(source.dialect().unwrap().dialect().as_str(), "zw3d:z3");
    assert_eq!(attr("zw3d.header_family"), Some("z3-768"));
    assert_eq!(attr("zw3d.preamble_bytes"), Some("768"));
    assert_eq!(attr("zw3d.header.line2"), Some("META2"));
    assert_eq!(attr("zw3d.header.line3"), Some("META3"));
    assert_eq!(attr("zw3d.header.line4"), Some("META4"));
    assert_eq!(
        attr("zw3d.markers"),
        Some("CGAT,DMAT,PMIDMAT,WINDOWSNT,ZWSOFT")
    );
    assert_eq!(attr("zw3d.marker.cgat.count"), Some("2"));
    assert_eq!(attr("zw3d.platform_hint"), Some("WINDOWSNT"));
    assert_eq!(attr("zw3d.preview_count"), Some("1"));
    assert_eq!(attr("zw3d.preview_formats"), Some("png"));

    let losses = &first.report().losses;
    assert!(losses
        .iter()
        .any(|l| Zw3dLossCode::DirectoryPending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| Zw3dLossCode::MetadataPending.matches(l)));
    assert!(losses.iter().any(|l| Zw3dLossCode::BodyPending.matches(l)));
    assert!(!losses
        .iter()
        .any(|l| Zw3dLossCode::PreviewPending.matches(l)));
    assert!(!losses
        .iter()
        .any(|l| Zw3dLossCode::ContainerNoncanonical.matches(l)));
}

#[test]
fn reports_noncanonical_preamble_and_missing_preview_losses() {
    let mut noncanon = build_768_container(*b"Z3", b"FIELD", b"", b"", b"");
    noncanon[0x0FF] = b'X';
    let decoded = Zw3dCodec
        .decode(&mut Cursor::new(&noncanon), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Zw3dLossCode::ContainerNoncanonical.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| Zw3dLossCode::PreviewPending.matches(l)));

    let truncated = noncanon[..200].to_vec();
    let trunc_decoded = Zw3dCodec
        .decode(&mut Cursor::new(&truncated), &DecodeOptions::default())
        .unwrap();
    assert!(trunc_decoded
        .report()
        .losses
        .iter()
        .any(|l| Zw3dLossCode::ContainerNoncanonical.matches(l)));
}

#[test]
fn classifies_vx_legacy_and_variant_and_respects_container_depth() {
    let vx = build_768_container(*b"VX", b"OLD", b"", b"", b"CGAT");
    let vx_dec = Zw3dCodec
        .decode(&mut Cursor::new(&vx), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        vx_dec
            .ir()
            .source
            .as_ref()
            .unwrap()
            .dialect()
            .unwrap()
            .dialect()
            .as_str(),
        "zw3d:vx-legacy"
    );

    let variant = b"Z3********\nPMIDMAT ZWSOFT".to_vec();
    let var_dec = Zw3dCodec
        .decode(&mut Cursor::new(&variant), &DecodeOptions::default())
        .unwrap();
    assert_eq!(
        var_dec
            .ir()
            .source
            .as_ref()
            .unwrap()
            .dialect()
            .unwrap()
            .dialect()
            .as_str(),
        "zw3d:z3-variant"
    );

    let container_opts = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let shallow = Zw3dCodec
        .decode(&mut Cursor::new(&vx), &container_opts)
        .unwrap();
    assert!(shallow.report().losses.is_empty());
    assert!(!shallow
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key("zw3d.markers"));
}

#[test]
fn truncations_and_session_limits_never_panic() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::codec::DecodeFailure;

    let full = build_768_container(*b"Z3", b"HDR", b"", b"", b"CGAT DMAT");
    for cut in [
        0_usize,
        1,
        8,
        32,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(&full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = Zw3dCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = Zw3dCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
    }

    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = Zw3dCodec
        .decode(&mut Cursor::new(&full), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
