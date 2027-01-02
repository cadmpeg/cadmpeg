// SPDX-License-Identifier: Apache-2.0
//! Integration tests for [`CatiaV4Codec`].

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::CatiaV4LossCode;
use crate::test_support::ModelBuilder;
use crate::CatiaV4Codec;

fn sample_model() -> Vec<u8> {
    ModelBuilder::default()
        .with_basic_record(
            1,
            "caduser",
            "03.10001.10.20",
            "CATIA SOLUTIONS V4      RELEASE 2.4 FR 4.2.4",
        )
        .with_named_element(2, "*PLN1")
        .with_named_element(3, "*SUR1")
        .with_named_element(4, "*FAC1")
        .with_named_element(5, "*CRV1")
        .with_named_element(6, "*VOL1")
        .with_named_element(7, "PartBody")
        .with_named_element(8, "*MASTER")
        .with_datamark(9, &["CAT_FR7_ITMCSG", "CAT_NLS_SUPPORT"])
        .with_summary_counts(1, 1, 1, 1)
        .with_index_words(4)
        .build()
}

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::service()).expect("context");
    let conf = CatiaV4Codec.detect(&ctx, view).expect("detect");
    ctx.finish_session().expect("finish session");
    conf
}

#[test]
fn detects_valid_v4_model_and_rejects_foreign_inputs() {
    let valid = sample_model();
    assert_eq!(detect_bytes(&valid), Confidence::High);

    assert_eq!(detect_bytes(&[]), Confidence::No);
    assert_eq!(detect_bytes(&valid[..160]), Confidence::No);
    assert_eq!(detect_bytes(b"V5_CFV2\0"), Confidence::No);
    assert_eq!(detect_bytes(&[b'A'; 400]), Confidence::No);

    let err = CatiaV4Codec
        .inspect(
            &mut Cursor::new(b"not a catia v4 file"),
            &InspectOptions::default(),
        )
        .expect_err("wrong format");
    assert!(matches!(err, CodecError::WrongFormat(_)));

    let err = CatiaV4Codec
        .decode(&mut Cursor::new(b"V5_CFV2\0"), &DecodeOptions::default())
        .expect_err("wrong format");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn inspects_and_decodes_metadata_and_element_inventory() {
    let bytes = sample_model();
    let summary = CatiaV4Codec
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
        "catiav4:model"
    );
    assert_eq!(summary.entries.len(), 4);
    assert_eq!(summary.entries[0].name, "file-header");
    assert_eq!(summary.entries[1].name, "control-header");
    assert_eq!(summary.entries[2].name, "data");
    assert_eq!(summary.entries[3].name, "index");
    assert!(summary.losses.is_empty());

    let decoded = CatiaV4Codec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    let attr = |k: &str| source.attributes.get(k).map(String::as_str);
    assert_eq!(attr("catiav4.model_name"), Some("SAMPLE-V4"));
    assert_eq!(attr("catiav4.header_version"), Some("7"));
    assert_eq!(attr("catiav4.charset_tag"), Some("ASCI"));
    assert_eq!(attr("catiav4.platform_code"), Some("120"));
    assert_eq!(attr("catiav4.creator_user"), Some("caduser"));
    assert_eq!(attr("catiav4.modified_timestamp"), Some("03.10001.10.20"));
    assert_eq!(
        attr("catiav4.release"),
        Some("CATIA SOLUTIONS V4      RELEASE 2.4 FR 4.2.4")
    );
    assert_eq!(
        attr("catiav4.capability_tags"),
        Some("CAT_FR7_ITMCSG,CAT_NLS_SUPPORT")
    );
    assert_eq!(attr("catiav4.body_names"), Some("PartBody"));
    assert_eq!(attr("catiav4.plane_count"), Some("1"));
    assert_eq!(attr("catiav4.surface_count"), Some("1"));
    assert_eq!(attr("catiav4.face_count"), Some("1"));
    assert_eq!(attr("catiav4.volume_count"), Some("1"));
    assert_eq!(attr("catiav4.curve_count"), Some("1"));
    assert_eq!(attr("catiav4.data_trailer"), Some("TCX-0001"));
    assert_eq!(attr("catiav4.index_trailer"), Some("TCX-0002"));

    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::GeometryPending.matches(note)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::IndexPending.matches(note)));
}

#[test]
fn reports_noncanonical_framing_and_unreadable_records() {
    let bad = ModelBuilder::default()
        .with_data_words_override(99)
        .with_sentinels(0)
        .with_raw_data_record(vec![0, 0, 0, 1, 0, 0, 0, 0])
        .build();
    let decoded = CatiaV4Codec
        .decode(&mut Cursor::new(&bad), &DecodeOptions::default())
        .expect("decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::ContainerNoncanonical.matches(note)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::HeaderUnreadable.matches(note)));
}

#[test]
fn reports_body_scan_cap_when_chunk_limit_is_exceeded() {
    let mut bytes = ModelBuilder::default().with_sentinels(0).build();
    for _ in 0..70 {
        let mut hdr = [0x40_u8; 80];
        hdr[0..4].copy_from_slice(&8_u32.to_be_bytes());
        bytes.extend_from_slice(&hdr);
        bytes.extend_from_slice(&[0_u8; 80]);
    }
    let decoded = CatiaV4Codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::BodyScanCapped.matches(note)));
}

#[test]
fn container_only_depth_skips_inventory_losses() {
    let bytes = sample_model();
    let decoded = CatiaV4Codec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert!(!source.attributes.contains_key("catiav4.record_count"));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::GeometryPending.matches(note)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::IndexPending.matches(note)));
}

#[test]
fn truncated_prefixes_never_panic_and_zero_input_limit_refuses_session() {
    use cadmpeg_core::decode::LimitScope;

    let bytes = sample_model();
    for len in [
        0usize,
        1,
        8,
        80,
        240,
        319,
        320,
        bytes.len() / 2,
        bytes.len() - 1,
    ] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        let _ = CatiaV4Codec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = CatiaV4Codec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 0;
    let err = CatiaV4Codec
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

#[test]
fn short_control_header_preserves_file_header_and_data_inventory() {
    let mut bytes = ModelBuilder::default()
        .with_named_element(1, "PartBody")
        .build();
    // Shrink Chunk 0 declared payload length below MIN_CONTROL_HEADER_LEN (0xA8).
    bytes[240..244].copy_from_slice(&16_u32.to_be_bytes());
    let decoded = CatiaV4Codec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode survives damaged control header");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("catiav4.model_name")
            .map(String::as_str),
        Some("SAMPLE-V4")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| CatiaV4LossCode::HeaderUnreadable.matches(note)));
}
