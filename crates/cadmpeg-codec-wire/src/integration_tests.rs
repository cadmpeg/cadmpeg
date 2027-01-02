// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `cadmpeg-codec-wire`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::dialect::Admission;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::WireLossCode;
use crate::test_support;
use crate::WireCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, view) = DecodeContext::from_root_bytes(bytes, &arena, &policy).expect("context");
    let confidence = WireCodec.detect(&ctx, view).expect("detect");
    ctx.finish_session().expect("session");
    confidence
}

fn decode_options(depth: DecodeDepth) -> DecodeOptions {
    DecodeOptions {
        demand: depth.into(),
        policy: DecodePolicy::service(),
        ..DecodeOptions::default()
    }
}

#[test]
fn detects_verified_pronom_wire_headers() {
    let prefix = [0x01, 0x02, 0x03, 0x04, 0x00, 0x00, 0x00, 0x00, 0, 0, 0, 0];
    let cases = [
        test_support::build_poweranimator_v7(prefix, b"payload"),
        test_support::build_studio_8_5(prefix, b"payload"),
        test_support::build_poweranimator_9_0(prefix, b"payload"),
        test_support::build_studio_9_0(prefix, b"payload"),
    ];
    for bytes in cases {
        assert_eq!(detect_bytes(&bytes), Confidence::High);
    }
}

#[test]
fn detects_unclassified_alias_banner_with_medium_confidence() {
    let prefix = [0_u8; 12];
    let v10 = test_support::build_banner(prefix, b"Alias Studio", 0x00, *b"10.0", b"");
    assert_eq!(detect_bytes(&v10), Confidence::Medium);
    let pa8 = test_support::build_banner(prefix, b"Alias PowerAnimator", b' ', *b"08.0", b"");
    assert_eq!(detect_bytes(&pa8), Confidence::Medium);
}

#[test]
fn rejects_non_wire_and_truncated_inputs() {
    let cases: [&[u8]; 6] = [
        b"",
        b"Alias PowerAnimator\0\0\0\0\x0007.",
        b"0123456789abAlias StudioXYZXYZXYZXYZXYZXYZ9.0",
        b"0123456789abAlias PowerAnimator\0\0\0\0\x0008.",
        b"0123456789abAlias Studio\0\0\0\0\0\0\0\0\0\0\0\0ABCD",
        b"# not a real binary model header\n",
    ];
    for bytes in cases {
        assert_eq!(detect_bytes(bytes), Confidence::No);
        assert!(matches!(
            WireCodec.inspect(&mut Cursor::new(bytes), &InspectOptions::default()),
            Err(CodecError::WrongFormat(_))
        ));
        assert!(matches!(
            WireCodec.decode(
                &mut Cursor::new(bytes),
                &decode_options(DecodeDepth::Design)
            ),
            Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
        ));
    }
}

#[test]
fn decodes_verified_poweranimator_v7_with_expected_metadata_and_losses() {
    let prefix = [0xDE, 0xAD, 0xBE, 0xEF, 0, 1, 2, 3, 4, 5, 6, 7];
    let bytes = test_support::build_poweranimator_v7(prefix, b"\x11\x22\x33\x44");
    let decoded = WireCodec
        .decode(
            &mut Cursor::new(&bytes),
            &decode_options(DecodeDepth::Design),
        )
        .expect("decode");

    let source = decoded.ir().source.as_ref().expect("source meta");
    let primary = source.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "wire:poweranimator-7");
    assert_eq!(primary.admission(), &Admission::Admitted);
    assert_eq!(
        source.attributes.get("wire.product").map(String::as_str),
        Some("Alias PowerAnimator")
    );
    assert_eq!(
        source
            .attributes
            .get("wire.pronom_puid")
            .map(String::as_str),
        Some("fmt/1916")
    );
    assert_eq!(
        source.attributes.get("wire.version").map(String::as_str),
        Some("07")
    );
    assert_eq!(
        source
            .attributes
            .get("wire.header_prefix_hex")
            .map(String::as_str),
        Some("deadbeef0001020304050607")
    );
    assert_eq!(
        source.attributes.get("wire.body_bytes").map(String::as_str),
        Some("4")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::HeaderPrefixPending.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::MetadataPending.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::BodyPending.matches(loss)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::SourceDialectUnverified.matches(loss)));
}

#[test]
fn decodes_studio_and_poweranimator_9_headers_and_skips_body_loss_when_empty() {
    let prefix = [0_u8; 12];
    let cases = [
        (
            test_support::build_studio_8_5(prefix, b""),
            "wire:studio-8.5",
            "fmt/1170",
            "8.5",
        ),
        (
            test_support::build_poweranimator_9_0(prefix, b""),
            "wire:poweranimator-9.0",
            "fmt/1171",
            "9.0",
        ),
        (
            test_support::build_studio_9_0(prefix, b""),
            "wire:studio-9.0",
            "fmt/1175",
            "9.0",
        ),
    ];
    for (bytes, expected_dialect, expected_puid, expected_version) in cases {
        let decoded = WireCodec
            .decode(
                &mut Cursor::new(&bytes),
                &decode_options(DecodeDepth::Design),
            )
            .expect("decode");
        let source = decoded.ir().source.as_ref().expect("source meta");
        assert_eq!(
            source
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            expected_dialect
        );
        assert_eq!(
            source.dialects().expect("dialects").primary().admission(),
            &Admission::Admitted
        );
        assert_eq!(
            source
                .attributes
                .get("wire.pronom_puid")
                .map(String::as_str),
            Some(expected_puid)
        );
        assert_eq!(
            source.attributes.get("wire.version").map(String::as_str),
            Some(expected_version)
        );
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| WireLossCode::BodyPending.matches(loss)));
    }
}

#[test]
fn residual_banner_charges_dialect_unverified_and_noncanonical_padding_is_reported() {
    let prefix = [0_u8; 12];
    let v10 = test_support::build_banner(prefix, b"Alias Studio", 0x00, *b"10.0", b"body");
    let decoded = WireCodec
        .decode(&mut Cursor::new(&v10), &decode_options(DecodeDepth::Design))
        .expect("decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "wire:unknown"
    );
    assert_eq!(
        source.dialects().expect("dialects").primary().admission(),
        &Admission::Residual
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::SourceDialectUnverified.matches(loss)));

    let odd_pad =
        test_support::build_with_noncanonical_padding(prefix, b"Alias Studio", *b"9.0", b"");
    let decoded_pad = WireCodec
        .decode(
            &mut Cursor::new(&odd_pad),
            &decode_options(DecodeDepth::Container),
        )
        .expect("decode");
    assert_eq!(
        decoded_pad
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "wire:studio-9.0"
    );
    assert!(decoded_pad
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::ContainerNoncanonical.matches(loss)));
    assert!(!decoded_pad
        .report()
        .losses
        .iter()
        .any(|loss| WireLossCode::BodyPending.matches(loss)));
}

#[test]
fn inspect_reports_header_regions_and_trailing_body() {
    let prefix = [0_u8; 12];
    let bytes = test_support::build_studio_9_0(prefix, b"abcdef");
    let summary = WireCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "wire:studio-9.0"
    );
    let names: Vec<&str> = summary.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["header-prefix", "product-header", "version-banner", "body"]
    );
}

#[test]
fn truncations_and_session_limits_never_panic() {
    use cadmpeg_core::decode::LimitScope;

    let full = test_support::build_studio_9_0([0_u8; 12], b"abcdef");
    for cut in [
        0_usize,
        1,
        8,
        24,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(&full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = WireCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = WireCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
    }

    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = WireCodec
        .decode(&mut Cursor::new(&full), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
