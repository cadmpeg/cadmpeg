// SPDX-License-Identifier: Apache-2.0
//! Boundary integration, metadata, ACIS probing, and OLE2 disambiguation tests
//! for [`CkdCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::compound::compound_fixture;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::stored_archive;

use crate::loss::CkdLossCode;
use crate::test_support::{
    build_cfb, foreign_alibre_cfb, foreign_dgn_v8_cfb, foreign_inventor_cfb, foreign_ironcad_cfb,
    foreign_nwd_cfb, foreign_office_word_cfb, foreign_revit_cfb, foreign_solidedge_cfb,
    foreign_solidworks_cfb, foreign_uncorroborated_partdata_cfb, synthetic_acis_sab,
    synthetic_acis_sat, synthetic_binary_cadkey_nul_ckd, synthetic_binary_keycreator_ckd,
    synthetic_cadkey_tier2_cfb, synthetic_ckd_nul_prefix, synthetic_keycreator_cfb, CfbNode,
};
use crate::CkdCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    CkdCodec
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
    let result = CkdCodec.detect_whole(&ctx, whole).expect("detect_whole");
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
fn detects_cfb_and_binary_ckd_variants_at_high_confidence() {
    for (label, fixture) in [
        ("keycreator_cfb", synthetic_keycreator_cfb()),
        ("cadkey_tier2_cfb", synthetic_cadkey_tier2_cfb()),
        ("binary_keycreator", synthetic_binary_keycreator_ckd()),
        ("binary_cadkey_nul", synthetic_binary_cadkey_nul_ckd()),
        ("ckd_nul_prefix", synthetic_ckd_nul_prefix()),
    ] {
        assert_eq!(
            confidence(&CkdCodec, &fixture),
            Confidence::High,
            "prefix detect failed for `{label}`"
        );
        assert_eq!(
            detect_whole(&fixture),
            Confidence::High,
            "whole detect failed for `{label}`"
        );
    }
}

#[test]
fn strictly_rejects_foreign_ole2_zip_binary_acis_and_prose_inputs() {
    let foreign_inputs: &[(&str, Vec<u8>)] = &[
        ("empty", Vec::new()),
        ("short", b"CKD".to_vec()),
        ("solidworks_cfb", foreign_solidworks_cfb()),
        ("inventor_cfb", foreign_inventor_cfb()),
        ("alibre_cfb", foreign_alibre_cfb()),
        ("ironcad_cfb", foreign_ironcad_cfb()),
        ("solidedge_cfb", foreign_solidedge_cfb()),
        ("revit_cfb", foreign_revit_cfb()),
        ("nwd_cfb", foreign_nwd_cfb()),
        ("dgn_v8_cfb", foreign_dgn_v8_cfb()),
        ("office_word_cfb", foreign_office_word_cfb()),
        (
            "uncorroborated_partdata_cfb",
            foreign_uncorroborated_partdata_cfb(),
        ),
        ("generic_empty_cfb", compound_fixture()),
        (
            "generic_zip",
            stored_archive(&[("KeyCreator.ckd", b"not ckd zip")]),
        ),
        ("bare_acis_sab", synthetic_acis_sab(21_800)),
        ("bare_acis_sat", synthetic_acis_sat(700, "1")),
        (
            "dwg_ac1032",
            b"AC1032\x00\x00\x00\x00\x00\x00\x00\x00".to_vec(),
        ),
        (
            "step_iso",
            b"ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('AP214'));\nENDSEC;\n".to_vec(),
        ),
        (
            "prose_cadkey",
            b"CADKEY is a 3D mechanical design application.\n".to_vec(),
        ),
        (
            "prose_keycreator",
            b"KeyCreator supports direct modeling with ACIS.\n".to_vec(),
        ),
        (
            "prose_kubotek",
            b"Kubotek develops direct CAD tools.\n".to_vec(),
        ),
        (
            "bare_ckd_nul",
            b"CKD\0\x01\x02\x03\x04\x05\x06\x07\x08".to_vec(),
        ),
        (
            "random_png",
            vec![0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13],
        ),
    ];

    for (label, bytes) in foreign_inputs {
        assert_eq!(
            confidence(&CkdCodec, bytes),
            Confidence::No,
            "foreign input `{label}` must not be detected as CKD"
        );
        assert_eq!(
            detect_whole(bytes),
            Confidence::No,
            "foreign input `{label}` must not match detect_whole as CKD"
        );
        let err = CkdCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect_err("foreign input must be refused on forced decode");
        assert!(
            matches!(err, DecodeFailure::Codec(CodecError::WrongFormat(_))),
            "expected WrongFormat for `{label}`, got {err:?}"
        );
    }
}

#[test]
fn decodes_keycreator_cfb_metadata_acis_segments_and_typed_losses_deterministically() {
    let fixture = synthetic_keycreator_cfb();
    let summary = CkdCodec
        .inspect(&mut Cursor::new(&fixture), &InspectOptions::default())
        .expect("inspect CFB succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "ckd:cfb"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "KeyCreator" && e.role == ContainerRole::Storage));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "KeyCreator/ACIS" && e.role == ContainerRole::ModelData));
    assert!(summary.entries.iter().any(|e| e.name == "acis/000-sab"
        && e.attributes.get("source_stream").map(String::as_str) == Some("KeyCreator/ACIS")));
    assert!(summary.entries.iter().any(|e| e.name == "acis/001-sat"
        && e.attributes.get("acis_version").map(String::as_str) == Some("700")));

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
        "ckd:cfb"
    );
    assert_eq!(attr(&decoded_a, "ckd.container_framing"), Some("cfb"));
    assert_eq!(
        attr(&decoded_a, "ckd.title"),
        Some("Hydraulic Manifold Block")
    );
    assert_eq!(attr(&decoded_a, "ckd.author"), Some("KeyCreator Designer"));
    assert_eq!(
        attr(&decoded_a, "ckd.subject"),
        Some("Machined 6061-T6 Manifold")
    );
    assert_eq!(
        attr(&decoded_a, "ckd.application"),
        Some("Kubotek KeyCreator 2024.1")
    );
    assert_eq!(attr(&decoded_a, "ckd.application_version"), Some("2024.1"));
    assert_eq!(
        attr(&decoded_a, "ckd.company"),
        Some("Kubotek Example Works")
    );
    assert_eq!(attr(&decoded_a, "ckd.units"), Some("mm"));
    assert_eq!(attr(&decoded_a, "ckd.revision"), Some("C"));
    assert_eq!(attr(&decoded_a, "ckd.acis_segment_count"), Some("2"));
    assert_eq!(
        attr(&decoded_a, "ckd.acis.0.stream"),
        Some("KeyCreator/ACIS")
    );
    assert_eq!(attr(&decoded_a, "ckd.acis.0.offset"), Some("8"));
    assert_eq!(attr(&decoded_a, "ckd.acis.0.kind"), Some("sab"));
    assert_eq!(attr(&decoded_a, "ckd.acis.0.version"), Some("21800"));
    assert_eq!(
        attr(&decoded_a, "ckd.acis.1.stream"),
        Some("KeyCreator/ACIS")
    );
    assert_eq!(attr(&decoded_a, "ckd.acis.1.kind"), Some("sat"));
    assert_eq!(attr(&decoded_a, "ckd.acis.1.version"), Some("700"));

    let losses = &decoded_a.report().losses;
    assert!(losses
        .iter()
        .any(|l| CkdLossCode::EntityTablesDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| CkdLossCode::AcisBrepDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| CkdLossCode::LayersDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| CkdLossCode::LayoutsDecodePending.matches(l)));
    assert!(losses
        .iter()
        .any(|l| CkdLossCode::NotesDecodePending.matches(l)));
}

#[test]
fn decodes_tier2_cadkey_cfb_and_infers_units_from_acis_sat() {
    let fixture = synthetic_cadkey_tier2_cfb();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);

    assert_eq!(attr(&decoded, "ckd.title"), Some("Flange Plate"));
    assert_eq!(attr(&decoded, "ckd.author"), Some("CADKEY User"));
    assert_eq!(attr(&decoded, "ckd.application"), Some("CADKEY 19.0"));
    assert_eq!(attr(&decoded, "ckd.application_version"), Some("19.0"));
    assert_eq!(attr(&decoded, "ckd.units"), Some("in"));
    assert_eq!(attr(&decoded, "ckd.acis_segment_count"), Some("1"));
    assert_eq!(attr(&decoded, "ckd.acis.0.stream"), Some("ACIS"));
    assert_eq!(attr(&decoded, "ckd.acis.0.offset"), Some("0"));
}

#[test]
fn decodes_binary_ckd_variants_with_embedded_asm_and_sat_segments() {
    let fixture = synthetic_binary_keycreator_ckd();
    let summary = CkdCodec
        .inspect(&mut Cursor::new(&fixture), &InspectOptions::default())
        .expect("inspect binary CKD succeeds");
    assert_eq!(summary.container_kind, ContainerKind::Stream);
    assert_eq!(
        summary
            .dialects()
            .expect("classified")
            .primary()
            .dialect()
            .as_str(),
        "ckd:binary"
    );

    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
    assert_eq!(attr(&decoded, "ckd.container_framing"), Some("binary"));
    assert_eq!(
        attr(&decoded, "ckd.header_vendor"),
        Some("Kubotek KeyCreator")
    );
    assert_eq!(attr(&decoded, "ckd.header_version"), Some("2024.0"));
    assert_eq!(attr(&decoded, "ckd.title"), Some("Gearbox Cover"));
    assert_eq!(attr(&decoded, "ckd.author"), Some("M. Engineer"));
    assert_eq!(attr(&decoded, "ckd.units"), Some("in"));
    assert_eq!(attr(&decoded, "ckd.acis_segment_count"), Some("2"));
    assert_eq!(attr(&decoded, "ckd.acis.0.stream"), Some("body"));
    assert_eq!(attr(&decoded, "ckd.acis.0.kind"), Some("asm-sab"));
    assert_eq!(attr(&decoded, "ckd.acis.0.version"), Some("22400"));
    assert_eq!(attr(&decoded, "ckd.acis.1.kind"), Some("sat"));

    let nul_decoded = decode_with_depth(&synthetic_binary_cadkey_nul_ckd(), DecodeDepth::Design);
    assert_eq!(attr(&nul_decoded, "ckd.header_vendor"), Some("CADKEY"));
    assert_eq!(attr(&nul_decoded, "ckd.header_version"), Some("19.0"));
    assert_eq!(attr(&nul_decoded, "ckd.title"), Some("Legacy Bracket"));
    assert_eq!(attr(&nul_decoded, "ckd.units"), Some("mm"));
    assert_eq!(attr(&nul_decoded, "ckd.acis_segment_count"), Some("1"));
}

#[test]
fn reports_metadata_unreadable_on_corrupt_ole_summary_stream() {
    let fixture = build_cfb(
        None,
        &[
            CfbNode::Stream("KeyCreator", b"EntityTable\0"),
            CfbNode::Stream("\u{5}SummaryInformation", b"corrupt-property-set-bytes"),
        ],
    );
    let decoded = decode_with_depth(&fixture, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CkdLossCode::MetadataUnreadable.matches(l)));
}

#[test]
fn container_only_depth_skips_body_scanning_and_pending_losses() {
    let fixture = synthetic_binary_keycreator_ckd();
    let decoded = decode_with_depth(&fixture, DecodeDepth::Container);
    assert_eq!(attr(&decoded, "ckd.container_framing"), Some("binary"));
    assert_eq!(attr(&decoded, "ckd.header_version"), Some("2024.0"));
    assert_eq!(attr(&decoded, "ckd.title"), None);
    assert_eq!(attr(&decoded, "ckd.acis_segment_count"), None);
    assert!(decoded.report().losses.is_empty());
}

#[test]
fn a_stream_with_a_damaged_chain_is_given_up_once() {
    let mut bytes = crate::test_support::synthetic_keycreator_cfb();
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "PartData");
    let decoded = CkdCodec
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
fn truncated_prefixes_never_panic_and_zero_input_limit_refuses_session() {
    use cadmpeg_core::decode::LimitScope;

    let bytes = synthetic_binary_keycreator_ckd();
    for len in [0usize, 1, 8, 16, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        let _ = CkdCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = CkdCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 0;
    let err = CkdCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                policy,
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
