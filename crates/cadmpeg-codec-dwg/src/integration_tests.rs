// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`DwgCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::DwgLossCode;
use crate::test_support::{
    build_r13_dwg, build_r2004_dwg, build_r2007_dwg, R2004Fault, R2004FixtureSpec,
};
use crate::DwgCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let confidence = DwgCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn detects_all_supported_dwg_versions_and_rejects_false_positives() {
    for tag in [*b"AC1012", *b"AC1014", *b"AC1015"] {
        let dwg = build_r13_dwg(tag, true, false);
        assert_eq!(detect_bytes(&dwg), Confidence::High);
    }
    for (tag, utf16) in [
        (b"AC1018", false),
        (b"AC1024", true),
        (b"AC1027", true),
        (b"AC1032", true),
    ] {
        let dwg = build_r2004_dwg(&R2004FixtureSpec {
            version_tag: tag,
            utf16_metadata: utf16,
            ..R2004FixtureSpec::default()
        });
        assert_eq!(detect_bytes(&dwg), Confidence::High);
    }
    let r2007 = build_r2007_dwg(false);
    assert_eq!(detect_bytes(&r2007), Confidence::High);

    // Arbitrary ASCII text starting with AC10xx must not false-positive.
    assert_eq!(
        detect_bytes(b"AC1015 plain text document that is definitely not a DWG drawing"),
        Confidence::No
    );
    assert_eq!(detect_bytes(b"AC1032 text"), Confidence::No);
    // Pre-R13 version signatures and truncated headers stay outside detection.
    assert_eq!(
        detect_bytes(b"AC1009\x00\x00\x00\x00\x00\x00\x01"),
        Confidence::No
    );
    assert_eq!(detect_bytes(&r2007[..0x100]), Confidence::No);

    // Corrupted R2004 masked header magic rejects detection.
    let mut bad_r2004 = build_r2004_dwg(&R2004FixtureSpec::default());
    bad_r2004[0x80] ^= 0xFF;
    assert_eq!(detect_bytes(&bad_r2004), Confidence::No);

    // Forced inspect/decode on non-DWG returns WrongFormat.
    let err = DwgCodec
        .inspect(&mut Cursor::new(b"not a dwg"), &InspectOptions::default())
        .unwrap_err();
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_r13_r2004_r2007_and_r2018_containers() {
    let r2000 = build_r13_dwg(*b"AC1015", true, false);
    let summary = DwgCodec
        .inspect(&mut Cursor::new(&r2000), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.container_kind, ContainerKind::Binary);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1015"
    );
    assert!(summary.losses.is_empty());
    assert_eq!(summary.entries[0].name, "file-header");
    assert!(summary.entries.iter().any(|e| e.name == "AcDb:Header"));

    let r2018 = build_r2004_dwg(&R2004FixtureSpec::default());
    let summary = DwgCodec
        .inspect(&mut Cursor::new(&r2018), &InspectOptions::default())
        .unwrap();
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1032"
    );
    assert!(summary.losses.is_empty());
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "AcDb:AcDbObjects" && e.role == ContainerRole::ModelData));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "AcDb:AcDsPrototype_1b" && e.role == ContainerRole::AcisBinary));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "AcDb:Preview" && e.role == ContainerRole::Image));

    let r2007 = build_r2007_dwg(false);
    let summary = DwgCodec
        .inspect(&mut Cursor::new(&r2007), &InspectOptions::default())
        .unwrap();
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1021"
    );
    assert!(summary.losses.is_empty());
    assert!(summary.entries.iter().any(|e| e.name == "AcDb:AcDbObjects"));
}

#[test]
fn decodes_r2018_r2004_r2007_and_r2000_metadata_and_pending_losses() {
    let options = DecodeOptions::default();

    // R2018 (UTF-16LE SummaryInfo, PNG preview, AppInfo, AcDb:AcDbObjects + AcDsPrototype_1b)
    let r2018 = build_r2004_dwg(&R2004FixtureSpec::default());
    let decoded = DwgCodec.decode(&mut Cursor::new(&r2018), &options).unwrap();
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1032"
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.summary.title")
            .map(String::as_str),
        Some("Sample Bracket")
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.summary.author")
            .map(String::as_str),
        Some("CAD Engineer")
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.preview_formats")
            .map(String::as_str),
        Some("png")
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.app_info.name")
            .map(String::as_str),
        Some("AppInfoDataList")
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.app_info.product")
            .map(String::as_str),
        Some("AutoCAD")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ObjectsPending.matches(n)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::AcisStoragePending.matches(n)));

    // R2004 (ANSI SummaryInfo, BMP preview, ANSI AppInfo)
    let r2004 = build_r2004_dwg(&R2004FixtureSpec {
        version_tag: b"AC1018",
        utf16_metadata: false,
        with_acis_storage: false,
        png_preview: false,
        title: "Legacy Plate",
        author: "Draftsperson",
        ..R2004FixtureSpec::default()
    });
    let decoded_r2004 = DwgCodec.decode(&mut Cursor::new(&r2004), &options).unwrap();
    let src2004 = decoded_r2004.ir().source.as_ref().unwrap();
    assert_eq!(
        src2004.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1018"
    );
    assert_eq!(
        src2004
            .attributes
            .get("dwg.summary.title")
            .map(String::as_str),
        Some("Legacy Plate")
    );
    assert_eq!(
        src2004
            .attributes
            .get("dwg.preview_formats")
            .map(String::as_str),
        Some("bmp")
    );
    assert_eq!(
        src2004
            .attributes
            .get("dwg.app_info.product")
            .map(String::as_str),
        Some("AutoCAD 2004")
    );
    assert!(!decoded_r2004
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::AcisStoragePending.matches(n)));

    // R2007 (Reed-Solomon system pages + UTF-16LE SummaryInfo + BMP preview)
    let r2007 = build_r2007_dwg(false);
    let decoded_r2007 = DwgCodec.decode(&mut Cursor::new(&r2007), &options).unwrap();
    let src2007 = decoded_r2007.ir().source.as_ref().unwrap();
    assert_eq!(
        src2007.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1021"
    );
    assert_eq!(
        src2007
            .attributes
            .get("dwg.summary.title")
            .map(String::as_str),
        Some("R2007 Part")
    );
    assert_eq!(
        src2007
            .attributes
            .get("dwg.preview_formats")
            .map(String::as_str),
        Some("bmp")
    );
    assert!(decoded_r2007
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ObjectsPending.matches(n)));

    // R2000 (AC1015 flat locator table + BMP preview)
    let r2000 = build_r13_dwg(*b"AC1015", true, false);
    let decoded_r2000 = DwgCodec.decode(&mut Cursor::new(&r2000), &options).unwrap();
    let src2000 = decoded_r2000.ir().source.as_ref().unwrap();
    assert_eq!(
        src2000.dialects().unwrap().primary().dialect().as_str(),
        "dwg:ac1015"
    );
    assert_eq!(
        src2000
            .attributes
            .get("dwg.preview_formats")
            .map(String::as_str),
        Some("bmp")
    );
    assert!(decoded_r2000
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ObjectsPending.matches(n)));
}

#[test]
fn container_only_decode_skips_directory_expansion_and_pending_losses() {
    let broken_dir = build_r2004_dwg(&R2004FixtureSpec {
        fault: R2004Fault::CorruptSysPageType,
        ..R2004FixtureSpec::default()
    });
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let decoded = DwgCodec
        .decode(&mut Cursor::new(&broken_dir), &options)
        .unwrap();
    assert!(decoded.report().losses.is_empty());
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.version_tag")
            .map(String::as_str),
        Some("AC1032")
    );
}

#[test]
fn emits_every_noncanonical_error_and_work_cap_loss_code() {
    let options = DecodeOptions::default();

    // 1. ContainerNoncanonical (R13 CRC-16 mismatch, R2004 CRC-32 mismatch, R2007 file size mismatch)
    let bad_r15_crc = build_r13_dwg(*b"AC1015", false, true);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_r15_crc), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ContainerNoncanonical.matches(n)));

    let bad_r2004_crc = build_r2004_dwg(&R2004FixtureSpec {
        fault: R2004Fault::CorruptHeaderCrc,
        ..R2004FixtureSpec::default()
    });
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_r2004_crc), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ContainerNoncanonical.matches(n)));

    let bad_r2007_size = build_r2007_dwg(true);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_r2007_size), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ContainerNoncanonical.matches(n)));

    // 2. SectionDirectoryUnreadable (bad system page type)
    let bad_sys = build_r2004_dwg(&R2004FixtureSpec {
        fault: R2004Fault::CorruptSysPageType,
        ..R2004FixtureSpec::default()
    });
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_sys), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::SectionDirectoryUnreadable.matches(n)));

    // 3. SectionEncrypted (security flags encrypt data & properties)
    let encrypted = build_r2004_dwg(&R2004FixtureSpec {
        security_flags: 0x0003,
        ..R2004FixtureSpec::default()
    });
    let dec = DwgCodec
        .decode(&mut Cursor::new(&encrypted), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::SectionEncrypted.matches(n)));
    assert!(!dec
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key("dwg.summary.title"));

    // 4. MetadataUnreadable (corrupted AcDb:Preview start sentinel)
    let bad_preview = build_r2004_dwg(&R2004FixtureSpec {
        fault: R2004Fault::CorruptPreviewSentinel,
        ..R2004FixtureSpec::default()
    });
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_preview), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::MetadataUnreadable.matches(n)));

    // 5. BodyScanCapped (R2004 RLE system page exceeds local work budget)
    let huge_rle = build_r2004_dwg(&R2004FixtureSpec {
        fault: R2004Fault::HugeRlePageMap,
        ..R2004FixtureSpec::default()
    });
    let dec = DwgCodec
        .decode(&mut Cursor::new(&huge_rle), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::BodyScanCapped.matches(n)));
}

#[test]
fn respects_decode_policy_input_size_refusal() {
    let r2018 = build_r2004_dwg(&R2004FixtureSpec::default());
    let mut policy = DecodePolicy::service();
    policy.limits.max_input_bytes = 128;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let err = DwgCodec
        .decode(&mut Cursor::new(&r2018), &options)
        .unwrap_err();
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(_))
    ));
}
