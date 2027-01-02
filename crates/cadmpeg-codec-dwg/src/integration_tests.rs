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
    build_db_dwg, build_r13_dwg, build_r2004_dwg, build_r2007_dwg, DbFault, R2004Fault,
    R2004FixtureSpec,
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
    // Truncated pre-R13 headers stay outside detection.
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

#[test]
fn decodes_database_sections_across_all_three_containers_and_validates_ir() {
    let options = DecodeOptions::default();
    for tag in [*b"AC1015", *b"AC1021", *b"AC1032"] {
        let dwg = build_db_dwg(tag, 4, Some(0), DbFault::None);
        let decoded = DwgCodec.decode(&mut Cursor::new(&dwg), &options).unwrap();
        let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
        assert_eq!(
            attrs.get("dwg.units").map(String::as_str),
            Some("millimeters")
        );
        assert_eq!(
            attrs.get("dwg.handle_map_entries").map(String::as_str),
            Some("4")
        );
        assert_eq!(attrs.get("dwg.object_count").map(String::as_str), Some("4"));
        assert!(!attrs.contains_key("dwg.malformed_records"));
        assert!(!attrs.contains_key("dwg.unconsumed_records"));
        assert!(!attrs.contains_key("dwg.dangling_handles"));
        assert!(!attrs.contains_key("dwg.owner_cycles"));
        assert!(!attrs.contains_key("dwg.handle_crc_mismatches"));
        assert_eq!(
            decoded.ir().model.product_definitions[0]
                .units
                .as_ref()
                .map(|u| u.length),
            Some(cadmpeg_ir::design::units::UnitSymbol::Mm)
        );
        let report = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
        assert!(
            report.findings.is_empty(),
            "validation failed for {}: {:?}",
            String::from_utf8_lossy(&tag),
            report.findings
        );
    }
}

#[test]
fn resolves_units_from_insunits_then_measurement_then_unstated() {
    let options = DecodeOptions::default();
    // INSUNITS=0 falls back to MEASUREMENT=0 (inches).
    let meas_dwg = build_db_dwg(*b"AC1032", 0, Some(0), DbFault::None);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&meas_dwg), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.units")
            .map(String::as_str),
        Some("inches")
    );
    assert!(!dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::UnitsUnstated.matches(n)));

    // Neither INSUNITS nor AcDb:Template emits UnitsUnstated and leaves units None.
    let unstated_dwg = build_db_dwg(*b"AC1021", 0, None, DbFault::None);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&unstated_dwg), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.units")
            .map(String::as_str),
        Some("unstated")
    );
    assert!(dec.ir().model.product_definitions[0].units.is_none());
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::UnitsUnstated.matches(n)));
}

#[test]
fn isolates_malformed_and_unconsumed_records_and_reports_graph_faults() {
    let options = DecodeOptions::default();

    // Cut-off record before surviving PLACEHOLDER 0x31.
    let cutoff = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::CutOffRecord);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&cutoff), &options)
        .unwrap();
    let attrs = &dec.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs.get("dwg.object_count").map(String::as_str), Some("5"));
    assert_eq!(
        attrs.get("dwg.malformed_records").map(String::as_str),
        Some("1")
    );
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ObjectRecordMalformed.matches(n)));

    // False MS length past section end isolates only that record.
    let bad_ms = build_db_dwg(*b"AC1015", 4, Some(1), DbFault::FalseMsSize);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_ms), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.malformed_records")
            .map(String::as_str),
        Some("1")
    );

    // False R2010+ handle stream length isolates only that record.
    let bad_hs = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::FalseHandleStreamSize);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&bad_hs), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.malformed_records")
            .map(String::as_str),
        Some("1")
    );

    // Trailing unconsumed bits report ObjectRecordUnconsumed without failing decode.
    let uncons = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::UnconsumedBits);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&uncons), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.unconsumed_records")
            .map(String::as_str),
        Some("1")
    );
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::ObjectRecordUnconsumed.matches(n)));

    // Dangling handle reports HandleDangling.
    let dangling = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::DanglingHandle);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&dangling), &options)
        .unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::HandleDangling.matches(n)));

    // Owner cycle reports OwnerCycle without looping.
    let cycle = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::OwnerCycle);
    let dec = DwgCodec.decode(&mut Cursor::new(&cycle), &options).unwrap();
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::OwnerCycle.matches(n)));

    // Unparsed class type names the class in ObjectTypeUnparsed loss.
    let unparsed = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::UnparsedClass);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&unparsed), &options)
        .unwrap();
    assert!(dec.report().losses.iter().any(|n| {
        DwgLossCode::ObjectTypeUnparsed.matches(n) && n.message.contains("MY_CUSTOM_WIDGET")
    }));

    // R2000 second-header fallback recovers handle map when locator 2 is missing.
    let fallback = build_db_dwg(*b"AC1015", 4, Some(1), DbFault::SecondHeaderFallback);
    let dec = DwgCodec
        .decode(&mut Cursor::new(&fallback), &options)
        .unwrap();
    assert_eq!(
        dec.ir()
            .source
            .as_ref()
            .unwrap()
            .attributes
            .get("dwg.object_count")
            .map(String::as_str),
        Some("4")
    );
    assert!(dec
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::HandleMapFallback.matches(n)));

    // Encrypted database refuses object decoding cleanly.
    let encrypted = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::Encrypted);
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
        .contains_key("dwg.object_count"));
}

#[test]
fn refuses_oversized_logical_section_before_allocating() {
    use std::collections::BTreeMap;

    use crate::container::{
        read_logical_section, FileMetadataHeader, OpenedDocument, SectionEntry, SectionPageRef,
    };
    use crate::dialect::DwgVersion;
    use cadmpeg_core::decode::WorkBudget;

    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 1024 * 1024;
    let (ctx, root) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let opened = OpenedDocument {
        header: FileMetadataHeader {
            version: DwgVersion::Ac1032,
            maintenance_version: 0,
            preview_addr: 0,
            app_version: None,
            app_maintenance_version: None,
            codepage: 30,
            security_flags: 0,
            summary_info_addr: 0,
            vba_project_addr: 0,
            app_info_addr: 0,
        },
        sections: vec![SectionEntry {
            name: "AcDb:AcDbObjects".to_owned(),
            logical_size: 64 * 1024 * 1024,
            page_count: 1,
            max_page_size: 0x7400,
            compressed: false,
            encrypted: false,
            encoding: 1,
            flat_offset: None,
            pages: vec![SectionPageRef {
                page_id: 1,
                data_size: 0,
                uncomp_size: 0,
                start_offset: 0,
            }],
        }],
        page_map: BTreeMap::new(),
        page_count: 0,
        gap_count: 0,
        directory_loaded: true,
        losses: Vec::new(),
        given_up: Vec::new(),
    };
    let work = WorkBudget::new(2 * 1024 * 1024);
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let view = read_logical_section(
        &ctx,
        root,
        &opened,
        "AcDb:AcDbObjects",
        &work,
        &mut losses,
        &mut given_up,
    )
    .expect("oversized section should refuse with loss, not hard-error");
    assert!(view.is_none());
    assert!(losses
        .iter()
        .any(|n| DwgLossCode::SectionDirectoryUnreadable.matches(n)));
    ctx.finish_session().unwrap();
}

#[test]
fn charges_actual_retained_bytes_for_eed_and_xrecord_records() {
    use crate::bits::{EedChunk, RawHandle};
    use crate::ids::ObjectKey;
    use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord, XRecordData};
    use crate::record::{CommonData, CommonEntityData};

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut db = DwgDatabase::new(crate::dialect::DwgVersion::Ac1032, 30);
    let rec = ObjectRecord {
        key: ObjectKey::Handle(0x42),
        handle: 0x42,
        type_code: 0x4F,
        is_entity: false,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x42,
            eed: vec![EedChunk {
                app_handle: RawHandle {
                    code: 0,
                    size: 1,
                    value: 0x10,
                },
                bytes: vec![0xAA; 2048],
            }],
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::XRecord(Box::new(XRecordData {
            raw_bytes: vec![0x55; 4096],
            cloning: Some(1),
            objid_handles: vec![0x10; 16],
        })),
        unconsumed_bits: 0,
    };
    db.push_object(&ctx, rec).unwrap();
    assert!(
        db.retained_bytes >= 2048 + 4096 + 128,
        "retained_bytes={} must charge EED and XRECORD payloads",
        db.retained_bytes
    );
    ctx.finish_session().unwrap();
}

#[test]
fn class_index_resolves_ten_thousand_classes_accurately() {
    use crate::model::DwgDatabase;
    use crate::record::ClassEntry;

    let mut db = DwgDatabase::new(crate::dialect::DwgVersion::Ac1032, 30);
    let classes: Vec<ClassEntry> = (0..10_000_u16)
        .map(|i| ClassEntry {
            number: 500 + i,
            proxy_flags: 0,
            app_name: "App".to_owned(),
            cpp_name: format!("Cpp{i}"),
            dxf_name: format!("DXF_{i}"),
            is_zombie: false,
            item_class_id: 0x1F2,
            num_instances: 0,
            dwg_version: 0,
            maint_version: 0,
        })
        .collect();
    db.set_classes(classes);
    assert_eq!(db.class_index.len(), 10_000);
    assert_eq!(
        db.class_by_number(500).map(|c| c.dxf_name.as_str()),
        Some("DXF_0")
    );
    assert_eq!(
        db.class_by_number(10_499).map(|c| c.dxf_name.as_str()),
        Some("DXF_9999")
    );
    assert!(db.class_by_number(10_500).is_none());
}

#[test]
fn block_and_layout_tessellations_media_and_pmi_get_owners_at_birth() {
    use crate::dialect::DwgVersion;
    use crate::entities::mesh::Face3dEntity;
    use crate::entities::notes::text::{MtextData, TextData};
    use crate::ids::{self, ObjectKey};
    use crate::looks::parse::LooksObject;
    use crate::looks::types::RasterImageObject;
    use crate::model::{BlockHeaderEntry, DwgDatabase, LayoutEntry, ObjectPayload, ObjectRecord};
    use crate::record::{CommonData, CommonEntityData};
    use crate::structure::{self, DocumentProperties};
    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::pmi::PmiTarget;
    use cadmpeg_ir::tessellation::Meshed;
    use cadmpeg_ir::CadIr;
    use std::collections::BTreeSet;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let token = cadmpeg_ir::codec::Codec::native_token(&crate::DwgCodec);
    let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
    db.header.block_record_mspace = Some(0x10);
    db.header.block_record_pspace = Some(0x11);
    db.header.insunits = Some(4);

    for (h, name, lay_h) in [
        (0x10, "*Model_Space", None),
        (0x11, "*Paper_Space", Some(0x12)),
        (0x30, "TitleBlk", None),
    ] {
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(h),
                handle: h,
                type_code: 0x31,
                is_entity: false,
                common: CommonData::Object(Box::default()),
                payload: ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                    key: Some(ObjectKey::Handle(h)),
                    name: name.to_owned(),
                    layout_handle: lay_h,
                    ..BlockHeaderEntry::default()
                })),
                unconsumed_bits: 0,
            },
        )
        .unwrap();
    }
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x12),
            handle: 0x12,
            type_code: 0x52,
            is_entity: false,
            common: CommonData::Object(Box::default()),
            payload: ObjectPayload::Layout(Box::new(LayoutEntry {
                key: Some(ObjectKey::Handle(0x12)),
                name: "Sheet1".to_owned(),
                tab_order: 1,
                flags: 0,
                paper_width: Some(297.0),
                paper_height: Some(210.0),
                plot_paper_units: Some(1),
                block_header_handle: Some(0x11),
                active_viewport_handle: None,
                viewport_handles: Vec::new(),
            })),
            unconsumed_bits: 0,
        },
    )
    .unwrap();

    let ent_common = |h: u64, owner: u64| {
        CommonData::Entity(Box::new(CommonEntityData {
            handle: h,
            entmode: if owner == 0x10 { 2 } else { 0 },
            owner: Some(owner),
            ..CommonEntityData::default()
        }))
    };

    // 3DFACE in block (0x40) and layout (0x41)
    for (h, owner) in [(0x40, 0x30), (0x41, 0x11)] {
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(h),
                handle: h,
                type_code: 0x1C,
                is_entity: true,
                common: ent_common(h, owner),
                payload: ObjectPayload::Slice(Box::new(Face3dEntity {
                    corners: [
                        [0.0, 0.0, 0.0],
                        [10.0, 0.0, 0.0],
                        [10.0, 10.0, 0.0],
                        [0.0, 10.0, 0.0],
                    ],
                    invis_flags: 0,
                })),
                unconsumed_bits: 0,
            },
        )
        .unwrap();
    }
    // IMAGE in block (0x42)
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x42),
            handle: 0x42,
            type_code: 501,
            is_entity: true,
            common: ent_common(0x42, 0x30),
            payload: ObjectPayload::Slice(Box::new(LooksObject::RasterImage(Box::new(
                RasterImageObject {
                    origin: [0.0; 3],
                    uvec: [1.0, 0.0, 0.0],
                    vvec: [0.0, 1.0, 0.0],
                    image_size: [10.0, 5.0],
                    ..RasterImageObject::default()
                },
            )))),
            unconsumed_bits: 0,
        },
    )
    .unwrap();
    // TEXT in block (0x43) and MTEXT in layout (0x44)
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x43),
            handle: 0x43,
            type_code: 0x01,
            is_entity: true,
            common: ent_common(0x43, 0x30),
            payload: ObjectPayload::Slice(Box::new(TextData {
                elevation: 0.0,
                ins_pt: [0.0, 0.0],
                align_pt: [0.0, 0.0],
                extrusion: [0.0, 0.0, 1.0],
                thickness: 0.0,
                oblique: 0.0,
                rotation: 0.0,
                height: 2.5,
                width_factor: 1.0,
                text: "BLK".to_owned(),
                generation: 0,
                horiz_align: 0,
                vert_align: 0,
                style_handle: 0,
            })),
            unconsumed_bits: 0,
        },
    )
    .unwrap();
    db.push_object(
        &ctx,
        ObjectRecord {
            key: ObjectKey::Handle(0x44),
            handle: 0x44,
            type_code: 0x2C,
            is_entity: true,
            common: ent_common(0x44, 0x11),
            payload: ObjectPayload::Slice(Box::new(MtextData {
                ins_pt: [1.0, 2.0, 0.0],
                extrusion: [0.0, 0.0, 1.0],
                x_axis_dir: [1.0, 0.0, 0.0],
                rect_width: 20.0,
                rect_height: None,
                text_height: 3.0,
                attachment: 1,
                flow_dir: 1,
                extents_height: 3.0,
                extents_width: 10.0,
                text: "LAY".to_owned(),
                style_handle: 0,
                linespace_style: None,
                linespace_factor: None,
                bg_fill_flag: None,
                bg_fill_scale: None,
                bg_fill_color: None,
                bg_fill_trans: None,
                columns: None,
            })),
            unconsumed_bits: 0,
        },
    )
    .unwrap();

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let display_only = BTreeSet::new();
    let props = DocumentProperties::default();

    structure::blocks::seed_product_definitions(&db, &props, &display_only, &mut ir);
    crate::entities::curves::map::map_all(&db, &display_only, &mut ir, 1.0, &mut losses).unwrap();
    crate::looks::apply_looks(&ctx, token, &db, None, &display_only, &mut ir, &mut losses).unwrap();
    structure::map_database_structure(
        &ctx,
        token,
        &db,
        &props,
        &display_only,
        &mut ir,
        &mut losses,
    )
    .unwrap();
    crate::entities::notes::emit_notes(&db, &display_only, &mut ir, &mut losses);
    crate::looks::bind_all_appearances(&db, &display_only, &mut ir, &mut losses);
    ir.model
        .pmi
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));

    let blk_def_id = ids::block_definition_id(ObjectKey::Handle(0x30));
    let lay_def_id = ids::layout_definition_id(ObjectKey::Handle(0x12));

    let tess_owner = |h: u64| {
        let tid = ids::tessellation_id(ObjectKey::Handle(h));
        let t = ir.model.tessellations.iter().find(|t| t.id == tid).unwrap();
        match &t.of {
            Meshed::Definition { definition, .. } => definition.clone(),
            _ => panic!("expected Meshed::Definition"),
        }
    };
    assert_eq!(tess_owner(0x40), blk_def_id);
    assert_eq!(tess_owner(0x41), lay_def_id);

    let img_body = ids::body_id(ObjectKey::Handle(0x42));
    let blk_pd = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.id == blk_def_id)
        .unwrap();
    assert!(blk_pd.bodies.contains(&img_body));

    for (kind, h, expected_owner) in [("text", 0x43, &blk_def_id), ("mtext", 0x44, &lay_def_id)] {
        let pid = ids::pmi_id(kind, ObjectKey::Handle(h));
        let ann = ir.model.pmi.iter().find(|p| p.id == pid).unwrap();
        assert_eq!(
            ann.targets.iter().map(|t| &t.entity).collect::<Vec<_>>(),
            vec![&PmiTarget::Product {
                product: expected_owner.clone()
            }]
        );
    }

    let report = validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:#?}",
        report.findings
    );
    ctx.finish_session().unwrap();
}

#[test]
fn detects_inspects_and_decodes_all_supported_pre_r13_releases_and_refuses_unregistered_tags() {
    let ac140 = crate::legacy::tests::build_synthetic_ac140();
    let ac1009 = crate::legacy::tests::build_synthetic_ac1009(false);
    let make_tabled = |tag: [u8; 6]| -> Vec<u8> {
        let mut buf = vec![0_u8; 0x900];
        buf[0..6].copy_from_slice(&tag);
        buf[0x0C] = 0x01;
        buf[0x0D..0x0F].copy_from_slice(&3_u16.to_le_bytes()); // nentsec
        buf[0x0F..0x11].copy_from_slice(&5_u16.to_le_bytes()); // ntblsec
        buf[0x11..0x13].copy_from_slice(&120_u16.to_le_bytes()); // nvars
        buf[0x14..0x18].copy_from_slice(&0x800_u32.to_le_bytes()); // ent_start
        buf[0x18..0x1C].copy_from_slice(&0x800_u32.to_le_bytes()); // ent_end
        buf[0x1C..0x20].copy_from_slice(&0x800_u32.to_le_bytes()); // blocks_start
        buf[0x24..0x28].copy_from_slice(&0x800_u32.to_le_bytes()); // extras_start
        buf
    };
    let cases: [(&str, Vec<u8>); 6] = [
        ("dwg:ac1.40", ac140),
        ("dwg:ac2.10", make_tabled(*b"AC2.10")),
        ("dwg:ac1003", make_tabled(*b"AC1003")),
        ("dwg:ac1004", make_tabled(*b"AC1004")),
        ("dwg:ac1006", make_tabled(*b"AC1006")),
        ("dwg:ac1009", ac1009),
    ];
    let opts = DecodeOptions::default();
    for (dialect, bytes) in cases {
        assert_eq!(detect_bytes(&bytes), Confidence::High, "{dialect}");
        let summary = DwgCodec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .unwrap_or_else(|e| panic!("inspect {dialect} failed: {e}"));
        assert_eq!(summary.container_kind, ContainerKind::Binary);
        assert_eq!(
            summary.dialects().unwrap().primary().dialect().as_str(),
            dialect
        );
        let decoded = DwgCodec
            .decode(&mut Cursor::new(&bytes), &opts)
            .unwrap_or_else(|e| panic!("decode {dialect} failed: {e}"));
        assert_eq!(
            decoded
                .ir()
                .source
                .as_ref()
                .unwrap()
                .dialects()
                .unwrap()
                .primary()
                .dialect()
                .as_str(),
            dialect
        );
    }

    // Recognized pre-R13 signature without a registered dialect must not fall through to R13+ WrongFormat.
    let ac1002 = make_tabled(*b"AC1002");
    assert_eq!(detect_bytes(&ac1002), Confidence::No);
    let err_inspect = DwgCodec
        .inspect(&mut Cursor::new(&ac1002), &InspectOptions::default())
        .unwrap_err();
    assert!(
        matches!(err_inspect, CodecError::NotImplemented(ref msg) if msg.contains("AC1002")),
        "unexpected inspect error: {err_inspect:?}"
    );
    let err_decode = DwgCodec
        .decode(&mut Cursor::new(&ac1002), &opts)
        .unwrap_err();
    assert!(
        matches!(err_decode, DecodeFailure::Codec(CodecError::NotImplemented(ref msg)) if msg.contains("AC1002")),
        "unexpected decode error: {err_decode:?}"
    );
}

#[test]
fn preview_over_retained_budget_reports_loss_instead_of_dropping_silently() {
    let bytes = build_r13_dwg(*b"AC1015", true, false);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 16;
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let work = cadmpeg_core::decode::WorkBudget::new(100_000);
    let opened = crate::container::open(&ctx, root, false, &work).unwrap();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let preview =
        crate::metadata::extract_preview(&ctx, root, &opened, &work, &mut losses, &mut given_up)
            .unwrap()
            .expect("preview section");
    assert!(preview.image.is_none());
    assert!(
        losses.iter().any(|loss| {
            DwgLossCode::MetadataUnreadable.matches(loss) && loss.message.contains("budget")
        }),
        "losses: {losses:?}"
    );
    ctx.finish_session().unwrap();
}

#[test]
fn a_preview_image_without_its_signature_is_reported() {
    let mut bytes = build_r13_dwg(*b"AC1015", true, false);
    let block = bytes
        .windows(16)
        .position(|window| window == crate::metadata::PREVIEW_START_SENTINEL)
        .expect("preview block");
    // The sentinel, the size, the count and one entry come before the image.
    bytes[block + 16 + 4 + 1 + 9] = 0;
    let decoded = DwgCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DwgLossCode::MetadataUnreadable.matches(loss)));
}

#[test]
fn text_with_an_unpaired_surrogate_is_reported() {
    let replaced = |bytes: &[u8]| {
        let code = crate::loss::DwgLossCode::TextReplaced.note("").code;
        let decoded = DwgCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .unwrap();
        let losses = &decoded.report().losses;
        losses.iter().filter(|loss| loss.code == code).count()
    };
    let classes = build_db_dwg(*b"AC1032", 4, Some(1), DbFault::UnpairedClassName);
    assert_eq!(replaced(&classes), 1);
    let summary = build_r2004_dwg(&R2004FixtureSpec {
        title: "Bracket \u{e000}",
        ..R2004FixtureSpec::default()
    });
    assert_eq!(replaced(&summary), 1);
    assert_eq!(replaced(&build_r2004_dwg(&R2004FixtureSpec::default())), 0);
}

#[test]
fn corrupt_optional_metadata_and_acds_preserve_drawing_header() {
    let mut bytes = build_r2004_dwg(&R2004FixtureSpec::default());
    if let Some(pos) = bytes
        .windows(16)
        .position(|w| w == crate::metadata::PREVIEW_START_SENTINEL)
    {
        bytes[pos] ^= 0xFF;
    }
    let decoded = DwgCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("corrupt preview must not abort drawing decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("dwg.version_tag").map(String::as_str),
        Some("AC1032")
    );
    assert_eq!(
        source
            .attributes
            .get("dwg.summary.title")
            .map(String::as_str),
        Some("Sample Bracket")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::MetadataUnreadable.matches(n)));
}

#[test]
fn truncated_dwg_inputs_never_panic() {
    let samples = [
        build_r13_dwg(*b"AC1015", true, false),
        build_r2004_dwg(&R2004FixtureSpec::default()),
        build_r2007_dwg(false),
    ];
    for sample in &samples {
        let len = sample.len();
        for cut in [0, 1, 16, len / 2, len.saturating_sub(1)] {
            let slice = &sample[..cut.min(len)];
            // discarded-value: verifying truncated inputs return cleanly without panicking
            let _ = DwgCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
            // discarded-value: verifying truncated inputs return cleanly without panicking
            let _ = DwgCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        }
    }
}

#[test]
fn part_scoped_refusal_keeps_session_alive_and_preserves_header() {
    let r2018 = build_r2004_dwg(&R2004FixtureSpec::default());
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 0;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let decoded = DwgCodec
        .decode(&mut Cursor::new(&r2018), &options)
        .expect("zero per-expand cap must degrade sections instead of aborting");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s.attributes.get("dwg.version_tag"))
            .map(String::as_str),
        Some("AC1032")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::SectionDirectoryUnreadable.matches(n)));

    // Verify a Part-scoped refusal inside decode_acis_stream is isolated and
    // does not leave the DecodeContext fused.
    let arena = DecodeArena::new();
    let mut solid_policy = DecodePolicy::service();
    solid_policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &solid_policy).unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();
    let sat = b"23200 0 2 2 \n\
16 cadmpeg-test-app 15 ASM 232.0.0 ANY 24 Fri Jul 17 14:46:47 2026 \n\
1 1e-06 1.0e-10 \n\
spline $-1 -1 $-1 forward { cyl_spl_sur 0 intcurve forward { int_int_cur 0 full nubs 1 open 2 0 2 1 2 0 0 0 1 0 0 2 0 0 3 0 0 0 spline forward } } #\n\
End-of-ASM-data \n"
        .to_vec();
    let outcome = crate::entities::solids::decode_acis::decode_acis_stream(
        &ctx,
        &mut ir,
        0x42,
        crate::entities::solids::parser::SolidEntityKind::Solid3d,
        &crate::entities::solids::parser::AcisPayload::SatV1(sat),
        crate::entities::solids::decode_acis::DrawingScale {
            mm_per_unit: 1.0,
            units_unstated: false,
        },
        crate::entities::solids::decode_acis::SolidSink {
            losses: &mut losses,
            given_up: &mut given_up,
        },
    )
    .expect("part-scoped refusal inside ACIS decode must not abort session");
    assert!(outcome.is_none());
    assert!(
        ctx.resource_refusal().is_none(),
        "LimitScope::Part must not leak fuse onto DecodeContext"
    );
    assert!(
        !given_up.is_empty(),
        "part-scoped refusal inside ACIS stream must record a given-up part"
    );
    assert!(
        losses
            .iter()
            .any(|n| DwgLossCode::AcisDecodeFailed.matches(n)),
        "part-scoped refusal inside ACIS stream must record AcisDecodeFailed"
    );
    ctx.finish_session().unwrap();
}

#[test]
fn r2007_uncompressed_system_page_part_refusal_recovers_cleanly() {
    let r2007 = build_r2007_dwg(false);
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 0;
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let decoded = DwgCodec
        .decode(&mut Cursor::new(&r2007), &options)
        .expect("R2007 with zero per-expand allowance must preserve header");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s.attributes.get("dwg.version_tag"))
            .map(String::as_str),
        Some("AC1021")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| DwgLossCode::SectionDirectoryUnreadable.matches(n)));
}
