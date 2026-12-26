// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`VwxCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::VwxLossCode;
use crate::test_support::{
    build_record_stream, build_vwx, frame_snappy_blocks, snappy_block_from_literal,
    snappy_rle_block, VwxFixtureSpec,
};
use crate::VwxCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = VwxCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_vwx_documents_and_rejects_non_vwx_inputs() {
    let vwx = build_vwx(&VwxFixtureSpec::default());
    assert_eq!(detect_bytes(&vwx), Confidence::High);

    let vw_short_banner = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW26.0.4",
        ..VwxFixtureSpec::default()
    });
    assert_eq!(detect_bytes(&vw_short_banner), Confidence::High);

    assert_eq!(detect_bytes(b"PK\x03\x04not a vwx"), Confidence::No);
    assert_eq!(detect_bytes(&vwx[..0x50]), Confidence::No);

    let mut bad_magic = vwx.clone();
    bad_magic[0x3a] = b'X';
    assert_eq!(detect_bytes(&bad_magic), Confidence::No);
}

#[test]
fn inspects_uncompressed_and_snappy_documents_without_leaking_serial() {
    let records = build_record_stream(&[b"record-a", b"record-b"]);
    let raw_vwx = build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 195",
        format_version: 195,
        build: None,
        compression: 0,
        serial_bytes: b"SECRET-SERIAL!",
        body_bytes: &records,
        ..VwxFixtureSpec::default()
    });
    let summary = VwxCodec
        .inspect(&mut Cursor::new(&raw_vwx), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "vwx:document"
    );
    assert_eq!(summary.entries.len(), 3);
    assert_eq!(summary.entries[0].name, "outer-header");
    assert_eq!(summary.entries[0].role, ContainerRole::Metadata);
    assert_eq!(summary.entries[1].name, "document-header");
    assert_eq!(summary.entries[1].role, ContainerRole::Document);
    assert_eq!(summary.entries[2].name, "body-stream");
    assert_eq!(summary.entries[2].role, ContainerRole::ModelData);
    assert!(summary.losses.is_empty());
    let serialized = serde_json::to_string(&summary).unwrap();
    assert!(!serialized.contains("SECRET-SERIAL!"));

    let snappy_body = frame_snappy_blocks(&[
        snappy_block_from_literal(&records[..8]),
        snappy_block_from_literal(&records[8..]),
    ]);
    let compressed_vwx = build_vwx(&VwxFixtureSpec {
        version_banner: "VW21.0.3 VW27.0.5",
        format_version: 214,
        build: Some("BUILD: 664120"),
        compression: 1,
        body_bytes: &snappy_body,
        ..VwxFixtureSpec::default()
    });
    let summary = VwxCodec
        .inspect(
            &mut Cursor::new(&compressed_vwx),
            &InspectOptions::default(),
        )
        .unwrap();
    assert!(summary.losses.is_empty());
    assert_eq!(
        summary.entries[2]
            .attributes
            .get("block_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        summary.entries[0]
            .attributes
            .get("build")
            .map(String::as_str),
        Some("664120")
    );
}

#[test]
fn decodes_container_only_without_expanding_body() {
    let bad_snappy_payload = [0x04, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff];
    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        serial_bytes: b"PRIVATE-KEY-99",
        body_bytes: &bad_snappy_payload,
        ..VwxFixtureSpec::default()
    });
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let decoded = VwxCodec.decode(&mut Cursor::new(&vwx), &options).unwrap();
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source
            .attributes
            .get("vwx.version_banner")
            .map(String::as_str),
        Some("VectorWorks 210")
    );
    assert_eq!(
        source
            .attributes
            .get("vwx.format_version")
            .map(String::as_str),
        Some("210")
    );
    assert_eq!(
        source.attributes.get("vwx.build").map(String::as_str),
        Some("602791")
    );
    assert_eq!(
        source.attributes.get("vwx.compression").map(String::as_str),
        Some("snappy")
    );
    assert_eq!(
        source
            .attributes
            .get("vwx.snappy_block_count")
            .map(String::as_str),
        Some("1")
    );
    assert!(!source.attributes.contains_key("vwx.record_count"));
    assert!(decoded.report().losses.is_empty());

    let serialized = serde_json::to_string(decoded.ir()).unwrap();
    assert!(!serialized.contains("PRIVATE-KEY-99"));
}

#[test]
fn decodes_snappy_body_counts_parasolid_streams_and_emits_pending_losses() {
    let ps_payload_1 =
        b"prefix PS\x00\x00\x00\x10TRANSMIT FILE synthetic SCH_3301154_33103_13006 end";
    let ps_payload_2 =
        b"PS\x00\x00 header TRANSMIT FILE synthetic SCH_2800151_28002_13006 \x89PNG\r\n\x1a\n";
    let records = build_record_stream(&[ps_payload_1, ps_payload_2, b"plain-scene-record"]);
    let snappy_body = frame_snappy_blocks(&[snappy_block_from_literal(&records)]);
    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        body_bytes: &snappy_body,
        ..VwxFixtureSpec::default()
    });

    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = VwxCodec.decode(&mut Cursor::new(&vwx), &options).unwrap();
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source
            .attributes
            .get("vwx.record_count")
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        source
            .attributes
            .get("vwx.parasolid_stream_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("vwx.parasolid_schemas")
            .map(String::as_str),
        Some("SCH_2800151_28002_13006,SCH_3301154_33103_13006")
    );
    assert_eq!(
        source
            .attributes
            .get("vwx.png_image_count")
            .map(String::as_str),
        Some("1")
    );

    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodiesPending.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::ScenePending.matches(loss)));
}

#[test]
fn emits_container_noncanonical_when_header_lengths_disagree() {
    let vwx = build_vwx(&VwxFixtureSpec {
        declared_file_len_override: Some(999_999),
        doc_len_le_override: Some(0x10),
        ..VwxFixtureSpec::default()
    });
    let summary = VwxCodec
        .inspect(&mut Cursor::new(&vwx), &InspectOptions::default())
        .unwrap();
    assert!(summary
        .losses
        .iter()
        .any(|loss| VwxLossCode::ContainerNoncanonical.matches(loss)));
}

#[test]
fn emits_body_unreadable_for_corrupt_snappy_and_unknown_compression() {
    let bad_snappy = frame_snappy_blocks(&[vec![4, 0x01, 0x01]]);
    let vwx_corrupt = build_vwx(&VwxFixtureSpec {
        compression: 1,
        body_bytes: &bad_snappy,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx_corrupt), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodyUnreadable.matches(loss)));

    let vwx_unknown_comp = build_vwx(&VwxFixtureSpec {
        compression: 7,
        body_bytes: b"opaque",
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(
            &mut Cursor::new(&vwx_unknown_comp),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodyUnreadable.matches(loss)));
}

#[test]
fn emits_body_scan_capped_when_record_walk_exceeds_work_budget() {
    // 262,200 empty 8-byte records (~2.1 MiB unpacked) compressed into one small Snappy RLE block.
    let empty_record = 8_u64.to_le_bytes();
    let block = snappy_rle_block(&empty_record, 262_200 * 8);
    let snappy_body = frame_snappy_blocks(&[block]);
    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        body_bytes: &snappy_body,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodyScanCapped.matches(loss)));
}

#[test]
fn rejects_truncated_document_header_and_wrong_format() {
    let mut truncated = build_vwx(&VwxFixtureSpec {
        doc_header_len: 0x80,
        ..VwxFixtureSpec::default()
    });
    truncated.truncate(0x94 + 0x20);
    let err = VwxCodec
        .decode(&mut Cursor::new(&truncated), &DecodeOptions::default())
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::Malformed(_))
    ));

    let err = VwxCodec
        .decode(&mut Cursor::new(b"not a vwx"), &DecodeOptions::default())
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}
