// SPDX-License-Identifier: Apache-2.0
//! Boundary integration and disambiguation tests for [`NwdCodec`].

use std::io::Cursor;

use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage};
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::compound::compound_fixture;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::loss::NwdLossCode;
use crate::test_support::{
    foreign_inventor_cfb, foreign_revit_cfb, foreign_solidworks_cfb, synthetic_corrupt_zlib_nwd,
    synthetic_labeled_nwd, synthetic_navisworks_cfb, synthetic_nul_labeled_nwc,
    synthetic_nwc_by_body_markers, synthetic_nwc_cache, synthetic_nwd_document,
    synthetic_protected_nwd, synthetic_truncated_lcustream, zlib_compress,
};
use crate::NwdCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    NwdCodec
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
    let result = NwdCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn attr<'a>(decoded: &'a cadmpeg_ir::codec::DecodeResult, key: &str) -> Option<&'a str> {
    decoded.ir().source.as_ref().and_then(|source| {
        source
            .attributes
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, v)| v.as_str())
    })
}

#[test]
fn detects_nwd_nwc_labeled_and_cfb_variants_at_high_confidence() {
    for fixture in [
        synthetic_nwd_document(),
        synthetic_protected_nwd(),
        synthetic_nwc_cache(),
        synthetic_nwc_by_body_markers(),
        synthetic_labeled_nwd(),
        synthetic_nul_labeled_nwc(),
        synthetic_navisworks_cfb(),
    ] {
        assert_eq!(confidence(&NwdCodec, &fixture), Confidence::High);
        assert_eq!(detect_whole(&fixture), Confidence::High);
    }
}

#[test]
fn strictly_rejects_unrelated_binary_zip_ole2_and_prose_inputs() {
    let foreign_inputs: &[(&str, Vec<u8>)] = &[
        ("empty", Vec::new()),
        ("short", b"#LcUStream".to_vec()),
        ("truncated_lcustream", synthetic_truncated_lcustream()),
        ("revit_cfb", foreign_revit_cfb()),
        ("solidworks_cfb", foreign_solidworks_cfb()),
        ("inventor_cfb", foreign_inventor_cfb()),
        ("empty_cfb", compound_fixture()),
        (
            "generic_zip",
            stored_archive(&[("readme.txt", b"not navisworks")]),
        ),
        (
            "dwf_v6_zip",
            stored_archive(&[
                (
                    "manifest.xml",
                    br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
                ),
                ("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00 \n"),
            ]),
        ),
        ("dwf_legacy", b"(DWF V00.55)(Title 'Plan')(EndOfDWF)".to_vec()),
        ("dwg_ac1032", b"AC1032\x00\x00\x00\x00\x00\x00\x00\x00".to_vec()),
        (
            "ifc_step",
            b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\n".to_vec(),
        ),
        (
            "prose_navisworks",
            b"Navisworks is a 3D design review tool from Autodesk.\n".to_vec(),
        ),
        ("random_binary", vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13]),
    ];

    for (label, bytes) in foreign_inputs {
        assert_eq!(
            confidence(&NwdCodec, bytes),
            Confidence::No,
            "foreign input `{label}` must not be detected as NWD"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "foreign input `{label}` must not match detect_whole as NWD"
        );
    }

    // Forced decode on non-Navisworks inputs returns WrongFormat.
    for (label, bytes) in [
        ("revit_cfb", foreign_revit_cfb()),
        ("dwg", b"AC1032\x00\x00\x00\x00\x00\x00".to_vec()),
        ("dwf_legacy", b"(DWF V00.55)(EndOfDWF)".to_vec()),
        ("prose", b"Navisworks is a review tool.\n".to_vec()),
    ] {
        let err = NwdCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect_err("foreign input must be refused");
        assert!(
            matches!(err, DecodeFailure::Codec(CodecError::WrongFormat(_))),
            "expected WrongFormat for `{label}`, got {err:?}"
        );
    }
}

#[test]
fn decodes_canonical_nwd_metadata_streams_and_typed_losses_deterministically() {
    let fixture = synthetic_nwd_document();
    let summary = NwdCodec
        .inspect(&mut Cursor::new(&fixture), &InspectOptions::default())
        .expect("inspect succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "nwd:nwd"
    );

    let zlib_entries: Vec<_> = summary
        .entries
        .iter()
        .filter(|e| {
            matches!(
                e.storage,
                EntryStorage::Compressed {
                    method: CompressionMethod::Zlib,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(zlib_entries.len(), 5, "expected 5 zlib subsystem streams");
    assert!(zlib_entries
        .iter()
        .any(|e| e.role == ContainerRole::ModelData));
    assert!(zlib_entries
        .iter()
        .any(|e| e.role == ContainerRole::Section));
    assert!(zlib_entries
        .iter()
        .any(|e| e.role == ContainerRole::Auxiliary));
    assert!(zlib_entries
        .iter()
        .any(|e| e.role == ContainerRole::Properties));

    let decoded_a = decode_with_depth(&fixture, DecodeDepth::Design);
    let decoded_b = decode_with_depth(&fixture, DecodeDepth::Design);
    assert_eq!(decoded_a.ir(), decoded_b.ir());
    assert_eq!(decoded_a.report().losses, decoded_b.report().losses);

    assert_eq!(
        decoded_a
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "nwd:nwd"
    );
    assert_eq!(attr(&decoded_a, "nwd.container_framing"), Some("lcustream"));
    assert_eq!(attr(&decoded_a, "nwd.stream_version"), Some("1.1"));
    assert_eq!(attr(&decoded_a, "nwd.stream_mode"), Some("binary"));
    assert_eq!(attr(&decoded_a, "nwd.precision"), Some("double"));
    assert_eq!(attr(&decoded_a, "nwd.build"), Some("release"));
    assert_eq!(attr(&decoded_a, "nwd.chunk_format"), Some("lichunk-007"));
    assert_eq!(
        attr(&decoded_a, "nwd.product_schema"),
        Some("navisworks:448")
    );
    assert_eq!(attr(&decoded_a, "nwd.compression"), Some("lizlib"));
    assert_eq!(attr(&decoded_a, "nwd.zlib_stream_count"), Some("5"));
    assert_eq!(
        attr(&decoded_a, "nwd.title"),
        Some("Hospital Wing Federated Model")
    );
    assert_eq!(
        attr(&decoded_a, "nwd.author"),
        Some("BIM Coordination Team")
    );
    assert_eq!(
        attr(&decoded_a, "nwd.publisher"),
        Some("Example AEC Studio")
    );
    assert_eq!(
        attr(&decoded_a, "nwd.copyright"),
        Some("Copyright 2026 Example AEC Studio")
    );
    assert_eq!(
        attr(&decoded_a, "nwd.subject"),
        Some("MEP and Structural Review")
    );
    assert_eq!(
        attr(&decoded_a, "nwd.published_for"),
        Some("Design Review Milestone")
    );
    assert_eq!(attr(&decoded_a, "nwd.may_be_resaved"), Some("false"));
    assert_eq!(
        attr(&decoded_a, "nwd.prevent_property_export"),
        Some("true")
    );

    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::SceneGraphDecodePending.matches(l)));
    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::GeometryDecodePending.matches(l)));
    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::ViewpointsDecodePending.matches(l)));
    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::ClashTestsDecodePending.matches(l)));
    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::PropertyTablesDecodePending.matches(l)));
}

#[test]
fn distinguishes_nwc_cache_from_nwd_document() {
    for (label, fixture, expected_source) in [
        (
            "header_token",
            synthetic_nwc_cache(),
            "structural_frame.rvt",
        ),
        (
            "body_markers",
            synthetic_nwc_by_body_markers(),
            "bridge_deck.dwg",
        ),
        ("nul_labeled", synthetic_nul_labeled_nwc(), "ductwork.ifc"),
    ] {
        let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
        assert_eq!(
            decoded
                .ir()
                .source
                .as_ref()
                .expect("source")
                .dialects()
                .expect("dialects")
                .primary()
                .dialect()
                .as_str(),
            "nwd:nwc",
            "expected nwd:nwc for `{label}`"
        );
        assert_eq!(
            attr(&decoded, "nwd.source_file"),
            Some(expected_source),
            "source_file mismatch for `{label}`"
        );
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| NwdLossCode::GeometryDecodePending.matches(l)));
    }
}

#[test]
fn reports_password_protection_and_expiry_flags_without_bypassing() {
    let fixture = synthetic_protected_nwd();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);

    assert_eq!(attr(&decoded, "nwd.title"), Some("Confidential Tower"));
    assert_eq!(attr(&decoded, "nwd.author"), Some("Lead Coordinator"));
    assert_eq!(attr(&decoded, "nwd.password_protected"), Some("true"));
    assert_eq!(attr(&decoded, "nwd.display_at_password"), Some("true"));
    assert_eq!(attr(&decoded, "nwd.expiry_date"), Some("2027-06-30"));

    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::PasswordProtected.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::ExpiryPresent.matches(l)));
}

#[test]
fn decodes_cfb_wrapped_navisworks_with_ole_summary_info() {
    let fixture = synthetic_navisworks_cfb();
    let summary = NwdCodec
        .inspect(&mut Cursor::new(&fixture), &InspectOptions::default())
        .expect("inspect CFB succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert!(summary.entries.iter().any(|e| e.name == "NwdDocument"));

    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "nwd:nwd"
    );
    assert_eq!(attr(&decoded, "nwd.container_framing"), Some("cfb"));
    assert_eq!(attr(&decoded, "nwd.cfb_stream_count"), Some("2"));
    // OLE2 SummaryInformation supplies Title/Author before inner stream values.
    assert_eq!(attr(&decoded, "nwd.title"), Some("CFB Wrapped Plant"));
    assert_eq!(attr(&decoded, "nwd.author"), Some("OLE Author"));
    assert_eq!(attr(&decoded, "nwd.publisher"), Some("Example AEC Studio"));
}

#[test]
fn recovers_truncated_lcustream_under_nwd_unknown_with_losses() {
    let fixture = synthetic_truncated_lcustream();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "nwd:unknown"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::ContainerNoncanonical.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::SourceDialectUnverified.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::HeaderUnreadable.matches(l)));
}

#[test]
fn reports_corrupt_zlib_stream_when_lizlib_declared() {
    let fixture = synthetic_corrupt_zlib_nwd();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::CompressedStreamCorrupt.matches(l)));
}

#[test]
fn container_only_depth_skips_body_and_pending_losses() {
    let fixture = synthetic_nwd_document();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Container);
    assert_eq!(attr(&decoded, "nwd.stream_version"), Some("1.1"));
    assert_eq!(attr(&decoded, "nwd.zlib_stream_count"), Some("0"));
    assert_eq!(attr(&decoded, "nwd.title"), None);
    assert!(decoded.report().losses.is_empty());
}

#[test]
fn enforces_decompression_resource_limit_on_oversized_zlib_payload() {
    let mut fixture =
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec();
    let huge = vec![b'A'; 64 * 1024];
    fixture.extend_from_slice(&zlib_compress(&huge));

    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 1024;
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        policy,
        ..DecodeOptions::default()
    };
    let err = NwdCodec
        .decode(&mut Cursor::new(&fixture), &options)
        .expect_err("oversized zlib expansion must hit session resource limit");
    assert!(
        matches!(
            err,
            DecodeFailure::Codec(CodecError::ResourceLimit(limit))
                if limit.scope == cadmpeg_core::decode::LimitScope::Session
        ),
        "expected session-scoped ResourceLimit, got {err:?}"
    );
}

#[test]
fn a_stream_with_a_broken_chain_is_given_up() {
    let mut bytes = synthetic_navisworks_cfb();
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "\x05SummaryInformation");
    let decoded = NwdCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    let given_up = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .count();
    assert_eq!(given_up, 1);
}

#[test]
fn isolates_part_limit_on_zlib_scan_and_survives_truncation() {
    use cadmpeg_core::decode::LimitScope;

    let bytes = synthetic_corrupt_zlib_nwd();
    let mut part_opts = DecodeOptions::default();
    part_opts.policy.limits.max_decompressed_bytes_per_expand = 8;
    let decoded = NwdCodec
        .decode(&mut Cursor::new(&bytes), &part_opts)
        .expect("per-expand limit during zlib probing must not abort NWD");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| NwdLossCode::CompressedStreamCorrupt.matches(l)));

    let len = bytes.len();
    for cut in [0, 1, 16, len / 2, len - 1] {
        drop(NwdCodec.inspect(&mut Cursor::new(&bytes[..cut]), &InspectOptions::default()));
        drop(NwdCodec.decode(&mut Cursor::new(&bytes[..cut]), &DecodeOptions::default()));
    }

    let mut session_opts = DecodeOptions::default();
    session_opts.policy.limits.max_input_bytes = 0;
    let err = NwdCodec
        .decode(&mut Cursor::new(&bytes), &session_opts)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
