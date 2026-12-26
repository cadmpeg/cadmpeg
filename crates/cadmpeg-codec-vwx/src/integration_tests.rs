// SPDX-License-Identifier: Apache-2.0
//! End-to-end integration tests for [`VwxCodec`].

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::ContainerKind;

use crate::loss::VwxLossCode;
use crate::records::{kind, RecordHeaderLayout};
use crate::test_support::{
    build_class_record, build_class_record_for_version, build_dcdn_palette, build_doc_header,
    build_layer_record, build_legacy_doc_header, build_name_list_legacy, build_name_list_v195,
    build_name_list_v200, build_record, build_ref_table, build_vwx, build_vwx_legacy84,
    frame_snappy_blocks, snappy_block_from_literal, snappy_rle_block, VwxFixtureSpec,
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
fn detects_modern_and_legacy_vwx_documents_and_rejects_non_vwx_inputs() {
    let vwx = build_vwx(&VwxFixtureSpec::default());
    assert_eq!(detect_bytes(&vwx), Confidence::High);

    let vw_short_banner = build_vwx(&VwxFixtureSpec {
        version_banner: "VW24.0.0 VW26.0.4",
        ..VwxFixtureSpec::default()
    });
    assert_eq!(detect_bytes(&vw_short_banner), Confidence::High);

    let legacy = build_vwx_legacy84("VW12.5 VW12.5", 125, 0x20, &[]);
    assert_eq!(detect_bytes(&legacy), Confidence::High);

    assert_eq!(detect_bytes(b"PK\x03\x04not a vwx"), Confidence::No);
    assert_eq!(detect_bytes(&vwx[..0x50]), Confidence::No);

    let mut bad_magic = vwx.clone();
    bad_magic[0x3a] = b'X';
    assert_eq!(detect_bytes(&bad_magic), Confidence::No);
}

#[test]
fn inspects_uncompressed_and_snappy_documents_without_leaking_serial() {
    let mut records = Vec::new();
    records.extend_from_slice(&build_record(
        RecordHeaderLayout::V195,
        kind::USER_DATA,
        0,
        0,
        0x1000,
        [0; 16],
        b"record-a",
    ));
    records.extend_from_slice(&build_record(
        RecordHeaderLayout::V195,
        kind::END,
        0,
        0,
        0x1000,
        [0; 16],
        &[],
    ));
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
    let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [10.0, 20.0]);
    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        doc_header_override: Some(&doc),
        serial_bytes: b"PRIVATE-KEY-99",
        body_bytes: &bad_snappy_payload,
        ..VwxFixtureSpec::default()
    });
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let decoded = VwxCodec.decode(&mut Cursor::new(&vwx), &options).unwrap();
    assert_eq!(decoded.ir().up_axis, Some(UpAxis::Z));
    let root_def = &decoded.ir().model.product_definitions[0];
    assert_eq!(
        root_def.units.as_ref().map(|u| u.length),
        Some(UnitSymbol::Mm)
    );
    assert_eq!(
        root_def.units.as_ref().and_then(|u| u.angle),
        Some(UnitSymbol::Deg)
    );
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
fn decodes_nested_containers_tables_and_both_compressions() {
    for (ver, layout, doc_len, shift, compressed) in [
        (195, RecordHeaderLayout::V195, 0x9c0, -12, false),
        (210, RecordHeaderLayout::V200, 0x9e0, 0, true),
    ] {
        let doc = build_doc_header(
            doc_len,
            shift,
            1.0,
            "Feet & Inches",
            "\"",
            0,
            [500.0, 250.0],
        );
        let mut records = Vec::new();
        records.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0), (0x2000, 0)]));
        let names = if ver == 195 {
            build_name_list_v195(&[(0, ""), (2, "None"), (9, "GroupA")])
        } else {
            build_name_list_v200(&[(0, ""), (2, "None"), (9, "GroupA")])
        };
        records.extend_from_slice(&names);
        records.extend_from_slice(&build_dcdn_palette(layout, 0x1000));
        records.extend_from_slice(&build_class_record(layout, 2, 0x1000, 0x80, 0));
        records.extend_from_slice(&build_layer_record(
            layout, ver, 1, 0x1000, 1, 0, 1219.2, 48.0, "Layer-1", "", "",
        ));
        records.extend_from_slice(&build_record(
            layout,
            kind::GROUP,
            9,
            2,
            0x2000,
            [1; 16],
            b"group",
        ));
        records.extend_from_slice(&build_record(
            layout,
            kind::BODY,
            0,
            2,
            0x3000,
            [2; 16],
            b"prefix PS\x00\x00\x00\x10TRANSMIT FILE synthetic SCH_3301154_33103_13006 end",
        ));
        records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3000, [0; 16], &[]));
        records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
        records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

        let body_bytes = if compressed {
            frame_snappy_blocks(&[snappy_block_from_literal(&records)])
        } else {
            records
        };
        let vwx = build_vwx(&VwxFixtureSpec {
            version_banner: if ver == 195 {
                "VectorWorks 195"
            } else {
                "VectorWorks 210"
            },
            format_version: ver,
            compression: u16::from(compressed),
            doc_header_override: Some(&doc),
            body_bytes: &body_bytes,
            ..VwxFixtureSpec::default()
        });

        let decoded = VwxCodec
            .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        assert_eq!(ir.up_axis, Some(UpAxis::Z));
        assert_eq!(
            ir.model
                .product_definitions
                .iter()
                .find(|d| d.is_root())
                .and_then(|d| d.units.as_ref())
                .map(|u| u.length),
            Some(UnitSymbol::In)
        );
        let attrs = &ir.source.as_ref().unwrap().attributes;
        assert_eq!(
            attrs.get("vwx.record_count").map(String::as_str),
            Some("10")
        );
        assert_eq!(attrs.get("vwx.name_count").map(String::as_str), Some("3"));
        assert_eq!(
            attrs.get("vwx.ref_table_slots").map(String::as_str),
            Some("2")
        );
        assert_eq!(attrs.get("vwx.class_count").map(String::as_str), Some("1"));
        assert_eq!(attrs.get("vwx.layer_count").map(String::as_str), Some("1"));
        assert_eq!(
            attrs.get("vwx.palette_count").map(String::as_str),
            Some("3")
        );
        assert_eq!(
            attrs.get("vwx.parasolid_stream_count").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            attrs.get("vwx.parasolid_schemas").map(String::as_str),
            Some("SCH_3301154_33103_13006")
        );
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|loss| VwxLossCode::BodiesPending.matches(loss)));
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| VwxLossCode::ScenePending.matches(loss)));
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| VwxLossCode::RecordTruncated.matches(loss)
                || VwxLossCode::RecordTreeAnomaly.matches(loss)));
    }
}

#[test]
fn decodes_legacy_format_versions_146_and_186() {
    for (ver, layout, doc_len, pri_off, sec_off) in [
        (146, RecordHeaderLayout::V146, 0x858, 0xf2, 0x624),
        (186, RecordHeaderLayout::V182, 0x8a8, 0x116, 0x658),
    ] {
        let doc = build_legacy_doc_header(doc_len, pri_off, sec_off, 25.4, "Millimeters", 0);
        let mut records = Vec::new();
        records.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0), (0x2000, 0)]));
        records.extend_from_slice(&build_name_list_legacy(
            layout,
            ver,
            &[(0, ""), (2, "None"), (9, "OldGroup")],
        ));
        records.extend_from_slice(&build_class_record_for_version(
            layout, ver, 2, 0x1000, 0x80, 0,
        ));
        records.extend_from_slice(&build_layer_record(
            layout, ver, 1, 0x1000, 1, 0, 100.0, 50.0, "Design-1", "", "",
        ));
        records.extend_from_slice(&build_record(
            layout,
            kind::GROUP,
            9,
            2,
            0x2000,
            [0; 16],
            b"grp",
        ));
        records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
        records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

        let vwx = build_vwx(&VwxFixtureSpec {
            version_banner: if ver == 146 {
                "VectorWorks 146"
            } else {
                "VectorWorks 186"
            },
            format_version: ver,
            compression: 0,
            doc_header_override: Some(&doc),
            body_bytes: &records,
            ..VwxFixtureSpec::default()
        });
        let decoded = VwxCodec
            .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        assert_eq!(
            ir.model.product_definitions[0]
                .units
                .as_ref()
                .map(|u| u.length),
            Some(UnitSymbol::Mm)
        );
        let attrs = &ir.source.as_ref().unwrap().attributes;
        assert_eq!(attrs.get("vwx.record_count").map(String::as_str), Some("7"));
        assert_eq!(attrs.get("vwx.name_count").map(String::as_str), Some("3"));
        assert_eq!(
            attrs.get("vwx.ref_table_slots").map(String::as_str),
            Some("2")
        );
        assert_eq!(attrs.get("vwx.class_count").map(String::as_str), Some("1"));
        assert_eq!(attrs.get("vwx.layer_count").map(String::as_str), Some("1"));
        assert!(!decoded.report().losses.iter().any(|loss| {
            VwxLossCode::RecordTruncated.matches(loss)
                || VwxLossCode::RecordTreeAnomaly.matches(loss)
                || (VwxLossCode::LayoutUnsupported.matches(loss)
                    && !loss.message.starts_with("structure decoding layout"))
        }));
        assert!(decoded.report().losses.iter().any(|loss| {
            VwxLossCode::LayoutUnsupported.matches(loss)
                && loss.message.starts_with("structure decoding layout")
        }));
    }
}

#[test]
fn reports_wrong_parent_address_and_cutoff_record_preserving_prefix() {
    let layout = RecordHeaderLayout::V200;
    let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let mut records = Vec::new();
    records.extend_from_slice(&build_record(
        layout,
        kind::LAYER,
        1,
        0,
        0x1000,
        [0; 16],
        &vec![0_u8; 0x250],
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        2,
        0,
        0x2000,
        [0; 16],
        b"child",
    ));
    records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
    records.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        3,
        0,
        0x1000,
        [0; 16],
        b"sibling",
    ));
    // Reopens closed container address 0x2000.
    records.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        4,
        0,
        0x2000,
        [0; 16],
        b"anomaly",
    ));
    let mut truncated = build_record(layout, kind::LINE, 5, 0, 0x1000, [0; 16], b"cut-off-bytes");
    truncated.truncate(truncated.len() - 5);
    records.extend_from_slice(&truncated);

    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 0,
        doc_header_override: Some(&doc),
        body_bytes: &records,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs.get("vwx.record_count").map(String::as_str), Some("5"));
    assert_eq!(
        attrs.get("vwx.tree_anomalies").map(String::as_str),
        Some("1")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::RecordTreeAnomaly.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::RecordTruncated.matches(loss)));
}

#[test]
fn accepts_post_end_user_data_matching_group_aux_tail_without_anomaly() {
    let layout = RecordHeaderLayout::V195;
    let doc = build_doc_header(0x9d4, -12, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let mut group_payload = vec![0_u8; 0x78];
    group_payload[0x40..0x48].copy_from_slice(&0x9000_u64.to_le_bytes());
    group_payload[0x48..0x50].copy_from_slice(&0xffef_ffff_ffff_ffff_u64.to_le_bytes());

    let mut records = Vec::new();
    records.extend_from_slice(&build_record(
        layout,
        kind::GROUP,
        1,
        0,
        0x1000,
        [0; 16],
        &group_payload,
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        2,
        0,
        0x2000,
        [0; 16],
        b"line",
    ));
    let mut end_rec = build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[0; 8]);
    end_rec[0x10..0x18].copy_from_slice(&0x7000_u64.to_le_bytes());
    records.extend_from_slice(&end_rec);
    records.extend_from_slice(&build_record(
        layout,
        kind::USER_DATA,
        0,
        0,
        0x9000,
        [0; 16],
        b"TDMD\x05\x00ndst\x00\x00\x00\x00\x00\x00",
    ));
    records.extend_from_slice(&build_record(
        layout,
        kind::END,
        0,
        0,
        0x1000,
        [0; 16],
        &[0; 8],
    ));

    let vwx = build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 199",
        format_version: 199,
        compression: 0,
        doc_header_override: Some(&doc),
        body_bytes: &records,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs.get("vwx.record_count").map(String::as_str), Some("5"));
    assert!(!attrs.contains_key("vwx.tree_anomalies"));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::RecordTreeAnomaly.matches(loss)));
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
fn emits_layout_unsupported_for_legacy84_big_endian_and_unknown_version() {
    let legacy = build_vwx_legacy84("VW12.5 VW12.5", 125, 0x20, b"opaque");
    let decoded_legacy = VwxCodec
        .decode(&mut Cursor::new(&legacy), &DecodeOptions::default())
        .unwrap();
    assert!(decoded_legacy
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::LayoutUnsupported.matches(loss)));

    let big_endian = build_vwx(&VwxFixtureSpec {
        body_flags: 0x0000,
        body_bytes: b"opaque",
        ..VwxFixtureSpec::default()
    });
    let decoded_be = VwxCodec
        .decode(&mut Cursor::new(&big_endian), &DecodeOptions::default())
        .unwrap();
    assert!(decoded_be
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::LayoutUnsupported.matches(loss)));

    let doc_9e0 = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let unknown_ver = build_vwx(&VwxFixtureSpec {
        format_version: 299,
        doc_header_override: Some(&doc_9e0),
        body_bytes: b"opaque",
        ..VwxFixtureSpec::default()
    });
    let decoded_ver = VwxCodec
        .decode(&mut Cursor::new(&unknown_ver), &DecodeOptions::default())
        .unwrap();
    assert!(decoded_ver
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::LayoutUnsupported.matches(loss)));
    assert!(!decoded_ver
        .ir()
        .source
        .as_ref()
        .unwrap()
        .attributes
        .contains_key("vwx.primary_unit"));
    assert!(decoded_ver.ir().model.product_definitions.is_empty());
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
    let header = build_record(
        RecordHeaderLayout::V200,
        kind::USER_DATA,
        0,
        0,
        0x1000,
        [0; 16],
        &[],
    );
    let marker = b"TRANSMIT FILE";
    let payload_len = 1_200_000_usize + marker.len();
    let total_len = u64::try_from(header.len() + payload_len).unwrap();
    let mut rec_prefix = header;
    rec_prefix[0..8].copy_from_slice(&total_len.to_le_bytes());
    let head_block = snappy_block_from_literal(&rec_prefix);
    let payload_block = snappy_rle_block(b"PS\x00\x00", 1_200_000_usize);
    let tail_block = snappy_block_from_literal(marker);
    let snappy_body = frame_snappy_blocks(&[head_block, payload_block, tail_block]);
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
fn decodes_snappy_block_above_16_mib_and_rejects_impossible_header() {
    let header = build_record(
        RecordHeaderLayout::V200,
        kind::USER_DATA,
        0,
        0,
        0x1000,
        [0; 16],
        &[],
    );
    let payload_len = 17 * 1024 * 1024_usize;
    let total_len = u64::try_from(header.len() + payload_len).unwrap();
    let mut rec_prefix = header;
    rec_prefix[0..8].copy_from_slice(&total_len.to_le_bytes());
    let head_block = snappy_block_from_literal(&rec_prefix);
    let big_block = snappy_rle_block(b"Z", payload_len);
    let snappy_body = frame_snappy_blocks(&[head_block, big_block]);
    let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
    let vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        doc_header_override: Some(&doc),
        body_bytes: &snappy_body,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let attrs = &decoded.ir().source.as_ref().unwrap().attributes;
    assert_eq!(attrs.get("vwx.record_count").map(String::as_str), Some("1"));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodyUnreadable.matches(loss)));

    let hostile_body = frame_snappy_blocks(&[vec![0x80, 0x80, 0x80, 0x08, 0x00, b'A']]);
    let hostile_vwx = build_vwx(&VwxFixtureSpec {
        compression: 1,
        doc_header_override: Some(&doc),
        body_bytes: &hostile_body,
        ..VwxFixtureSpec::default()
    });
    let decoded_hostile = VwxCodec
        .decode(&mut Cursor::new(&hostile_vwx), &DecodeOptions::default())
        .unwrap();
    assert!(decoded_hostile
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::BodyUnreadable.matches(loss)));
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

#[test]
fn decodes_design_layer_shapes_and_modelling_steps_cleanly() {
    let layout = RecordHeaderLayout::V200;
    let ab = 0x3c_usize; // payload-relative offset for format version 210

    let push_yx = |out: &mut Vec<u8>, x: f64, y: f64| {
        out.extend_from_slice(&y.to_le_bytes());
        out.extend_from_slice(&x.to_le_bytes());
    };

    // Design layer (type 31) with elevation 100.0 mm and name "Design Layer-1".
    let mut layer_payload = vec![0_u8; 0x242];
    layer_payload[0x1ac..0x1b4].copy_from_slice(&100.0_f64.to_le_bytes());
    layer_payload[0x1ec] = 1; // Design layer
    let layer_name: Vec<u8> = "Design Layer-1"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    layer_payload.extend_from_slice(&u32::try_from(layer_name.len()).unwrap().to_le_bytes());
    layer_payload.extend_from_slice(&layer_name);
    layer_payload.extend_from_slice(&0_u32.to_le_bytes());
    layer_payload.extend_from_slice(&0_u32.to_le_bytes());

    // Standalone 2D line (type 2).
    let mut line_payload = vec![0_u8; 0x18];
    push_yx(&mut line_payload, 0.0, 0.0);
    push_yx(&mut line_payload, 50.0, 0.0);
    line_payload.extend_from_slice(&0_u32.to_le_bytes());

    // Standalone 2D polyline (type 21) with one hidden side and one hole.
    let make_poly = |x0: f64, y0: f64, side: f64, hide_side_1: bool| {
        let mut p = vec![0_u8; ab];
        p.extend_from_slice(&[0, 0]);
        p.extend_from_slice(&4_u16.to_le_bytes());
        let verts = [
            (x0, y0, true),
            (x0 + side, y0, !hide_side_1),
            (x0 + side, y0 + side, true),
            (x0, y0 + side, true),
        ];
        for (vx, vy, vis) in verts {
            push_yx(&mut p, vx, vy);
            let fl: u32 = if vis { 0x80 } else { 0 };
            p.extend_from_slice(&fl.to_le_bytes());
            p.extend_from_slice(&0.0_f64.to_le_bytes());
            p.extend_from_slice(&0.0_f64.to_le_bytes());
        }
        p
    };
    let outer_poly = make_poly(0.0, 0.0, 20.0, true);
    let inner_hole = make_poly(5.0, 5.0, 10.0, false);

    // Damaged rectangle (truncated payload): must cost only itself.
    let bad_rect = vec![0_u8; ab + 4];

    // Rectangle profile helper for extrude / sweep / CSG.
    let make_rect = |ox: f64, oy: f64, w: f64, h: f64| {
        let mut p = vec![0_u8; ab];
        push_yx(&mut p, ox, oy);
        push_yx(&mut p, 1.0, 0.0);
        p.extend_from_slice(&w.to_le_bytes());
        p.extend_from_slice(&h.to_le_bytes());
        p
    };

    // Extrude (type 24) payload builder.
    let make_extrude = |bot: f64, top: f64| {
        let mut p = vec![0_u8; ab + 0xb8];
        let frame = [
            1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0,
        ];
        for (i, val) in frame.iter().enumerate() {
            let off = ab + 0x40 + i * 8;
            p[off..off + 8].copy_from_slice(&val.to_le_bytes());
        }
        p[ab + 0xa4..ab + 0xac].copy_from_slice(&bot.to_le_bytes());
        p[ab + 0xac..ab + 0xb4].copy_from_slice(&top.to_le_bytes());
        p
    };

    // CSG Subtract (type 84, opcode 0x03).
    let mut csg_sub = vec![0_u8; ab + 0xf6];
    csg_sub[ab + 0xf1] = 0x03;

    // Type 110 associative link record (kind=1).
    let mut link_rec = vec![0_u8; 0x28];
    link_rec[2..4].copy_from_slice(&1_u16.to_le_bytes());

    let mut body = Vec::new();
    let push = |out: &mut Vec<u8>, rt: u8, ref_num: u32, paddr: u64, uuid_seed: u8, pay: &[u8]| {
        out.extend_from_slice(&build_record(
            layout,
            rt,
            ref_num,
            0,
            paddr,
            [uuid_seed; 16],
            pay,
        ));
    };

    push(&mut body, kind::LAYER, 1, 0x1000, 1, &layer_payload);
    push(&mut body, kind::LINE, 2, 0x2000, 2, &line_payload);
    push(&mut body, kind::POLYLINE, 3, 0x2000, 3, &outer_poly);
    push(&mut body, kind::POLYLINE, 4, 0x3000, 4, &inner_hole);
    push(&mut body, kind::END, 0, 0x3000, 0, &[]);
    push(&mut body, kind::RECTANGLE, 5, 0x2000, 5, &bad_rect);
    push(&mut body, kind::CSG_SOLID, 6, 0x2000, 6, &csg_sub);
    push(
        &mut body,
        kind::EXTRUDE,
        7,
        0x4000,
        7,
        &make_extrude(0.0, 20.0),
    );
    push(
        &mut body,
        kind::RECTANGLE,
        8,
        0x5000,
        8,
        &make_rect(0.0, 0.0, 30.0, 20.0),
    );
    push(&mut body, kind::END, 0, 0x5000, 0, &[]);
    push(
        &mut body,
        kind::EXTRUDE,
        9,
        0x4000,
        9,
        &make_extrude(0.0, 20.0),
    );
    push(
        &mut body,
        kind::RECTANGLE,
        10,
        0x6000,
        10,
        &make_rect(5.0, 5.0, 10.0, 10.0),
    );
    push(&mut body, kind::END, 0, 0x6000, 0, &[]);
    push(&mut body, kind::END, 0, 0x4000, 0, &[]);
    push(&mut body, 110, 0, 0x2000, 11, &link_rec);
    push(&mut body, kind::END, 0, 0x2000, 0, &[]);
    push(&mut body, kind::END, 0, 0x1000, 0, &[]);

    let vwx = build_vwx(&VwxFixtureSpec {
        format_version: 210,
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();

    // Standalone line + outer polyline (with embedded hole); damaged rect skipped.
    assert_eq!(ir.geometry.bodies.len(), 2);
    // Two operand sketches + two operand extrudes + one CSG subtract feature.
    assert_eq!(ir.design.sketches.len(), 2);
    assert_eq!(ir.design.features.len(), 5);
    assert_eq!(ir.design.containers.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::ShapeHiddenSides.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::ShapeDamaged.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::SolidCacheMissing.matches(loss)));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::StepMissingBody.matches(loss)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| VwxLossCode::ConstraintUnread.matches(loss)));
}

#[test]
fn elevated_layer_2d_shapes_avoid_double_elevation_and_flag_symbols_and_indirect_cycles() {
    let layout = RecordHeaderLayout::V200;
    let push = |out: &mut Vec<u8>, rt: u8, ref_num: u32, parent: u64, pl: &[u8]| {
        out.extend_from_slice(&build_record(layout, rt, ref_num, 0, parent, [0; 16], pl));
    };
    let line_pl = |x1: f64, y1: f64, x2: f64, y2: f64| {
        let mut p = vec![0_u8; 0x18];
        p.extend_from_slice(&y1.to_le_bytes());
        p.extend_from_slice(&x1.to_le_bytes());
        p.extend_from_slice(&y2.to_le_bytes());
        p.extend_from_slice(&x2.to_le_bytes());
        p.extend_from_slice(&0_u32.to_le_bytes());
        p
    };
    let sym_inst_pl = |sym_ref: u32| {
        // v210 payload offsets: def_ref at 0x8e - 0x50 = 0x3e, mat at 0x96 - 0x50 = 0x46, scale at 0x100 - 0x50 = 0xb0.
        let mut p = vec![0_u8; 0xc8];
        p[0x3e..0x42].copy_from_slice(&sym_ref.to_le_bytes());
        let id_mat = [
            1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0,
        ];
        for (i, v) in id_mat.iter().enumerate() {
            p[0x46 + i * 8..0x46 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in [1.0_f64, 1.0, 1.0].iter().enumerate() {
            p[0xb0 + i * 8..0xb0 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
        }
        p
    };

    let mut body = Vec::new();
    body.extend_from_slice(&build_name_list_v200(&[(0, ""), (1, "L1"), (5, "SymA")]));
    // Design layer L1 with elevation 500.0 mm.
    let mut layer_pl = vec![0_u8; 0x242];
    layer_pl[0x1ac..0x1b4].copy_from_slice(&500.0_f64.to_le_bytes());
    layer_pl[0x1ec] = 1;
    let lname: Vec<u8> = "L1".encode_utf16().flat_map(u16::to_le_bytes).collect();
    layer_pl.extend_from_slice(&u32::try_from(lname.len()).unwrap().to_le_bytes());
    layer_pl.extend_from_slice(&lname);
    layer_pl.extend_from_slice(&0_u32.to_le_bytes());
    layer_pl.extend_from_slice(&0_u32.to_le_bytes());
    push(&mut body, kind::LAYER, 1, 0x1000, &layer_pl);
    let layer_addr = 0x2000_u64;
    // 1. Direct 2D line on elevated layer -> Z = 500.0.
    push(
        &mut body,
        kind::LINE,
        0,
        layer_addr,
        &line_pl(0.0, 0.0, 10.0, 0.0),
    );
    // 2. Group on elevated layer containing a 2D line -> Z = 500.0.
    push(&mut body, kind::GROUP, 0, layer_addr, &[]);
    push(
        &mut body,
        kind::LINE,
        0,
        0x3000,
        &line_pl(0.0, 10.0, 10.0, 10.0),
    );
    push(&mut body, kind::END, 0, 0x3000, &[]);
    // 3. PIO on elevated layer containing a 2D line -> must NOT get emitted at Z = 500.0.
    let mut pio_pl = vec![0_u8; 0x108];
    let pio_mat = [
        1.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 500.0,
    ];
    for (i, v) in pio_mat.iter().enumerate() {
        pio_pl[0xa0 + i * 8..0xa0 + (i + 1) * 8].copy_from_slice(&v.to_le_bytes());
    }
    push(&mut body, kind::PLUG_IN_OBJECT, 0, layer_addr, &pio_pl);
    push(
        &mut body,
        kind::LINE,
        0,
        0x4000,
        &line_pl(99.0, 99.0, 100.0, 99.0),
    );
    push(&mut body, kind::END, 0, 0x4000, &[]);
    // 4. Symbol instance on elevated layer -> emits LayoutUnsupported (height unverified).
    push(&mut body, kind::SYMBOL, 0, layer_addr, &sym_inst_pl(5));
    push(&mut body, kind::END, 0, layer_addr, &[]);

    // SymA containing: direct line (Z=0), group with line (Z=0), and group with indirect self-instance (cycle!).
    push(&mut body, kind::SYMBOL_DEFINITION, 5, 0x1000, &[]);
    push(
        &mut body,
        kind::LINE,
        0,
        0x5000,
        &line_pl(0.0, 20.0, 10.0, 20.0),
    );
    push(&mut body, kind::GROUP, 0, 0x5000, &[]);
    push(
        &mut body,
        kind::LINE,
        0,
        0x6000,
        &line_pl(0.0, 30.0, 10.0, 30.0),
    );
    push(&mut body, kind::SYMBOL, 0, 0x6000, &sym_inst_pl(5));
    push(&mut body, kind::END, 0, 0x6000, &[]);
    push(&mut body, kind::END, 0, 0x5000, &[]);
    push(&mut body, kind::END, 0, 0x1000, &[]);

    let vwx = build_vwx(&VwxFixtureSpec {
        format_version: 210,
        body_bytes: &body,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();

    // Expect 4 wire bodies: 2 on layer/group (z=500), 2 in SymA/group (z=0); PIO line excluded.
    assert_eq!(
        ir.geometry.bodies.len(),
        4,
        "PIO 2D line must not double-elevate"
    );
    let mut zs: Vec<f64> = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().z)
        .collect();
    zs.sort_by(f64::total_cmp);
    assert_eq!(zs.len(), 8);
    for z in &zs[..4] {
        assert!((*z - 0.0).abs() < 1.0e-6, "expected symdef z=0, got {z}");
    }
    for z in &zs[4..] {
        assert!((*z - 500.0).abs() < 1.0e-6, "expected layer z=500, got {z}");
    }
    assert!(
        decoded.report().losses.iter().any(|l| {
            VwxLossCode::LayoutUnsupported.matches(l) && l.message.contains("symbol instance")
        }),
        "expected elevated symbol instance LayoutUnsupported loss, got {:?}",
        decoded.report().losses
    );
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|l| VwxLossCode::ProductCycle.matches(l)),
        "expected indirect SymA -> Group -> SymA cycle to be caught"
    );
}

#[test]
fn legacy_186_2d_shapes_are_owned_by_root_definition() {
    let layout = RecordHeaderLayout::V182;
    let doc = build_legacy_doc_header(0x8a8, 0x116, 0x658, 25.4, "Millimeters", 0);
    let mut records = Vec::new();
    records.extend_from_slice(&build_ref_table(layout, 186, &[(0, 0), (0x2000, 0)]));
    records.extend_from_slice(&build_name_list_legacy(
        layout,
        186,
        &[(0, ""), (2, "None")],
    ));
    records.extend_from_slice(&build_class_record_for_version(
        layout, 186, 2, 0x1000, 0x80, 0,
    ));
    records.extend_from_slice(&build_layer_record(
        layout, 186, 1, 0x1000, 1, 0, 100.0, 0.0, "Design-1", "", "",
    ));
    let mut line_pl = vec![0_u8; 0x18];
    for v in [0.0_f64, 0.0, 0.0, 10.0] {
        line_pl.extend_from_slice(&v.to_le_bytes());
    }
    line_pl.extend_from_slice(&0_u32.to_le_bytes());
    records.extend_from_slice(&build_record(
        layout,
        kind::LINE,
        0,
        2,
        0x2000,
        [0; 16],
        &line_pl,
    ));
    records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));
    records.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x1000, [0; 16], &[]));

    let vwx = build_vwx(&VwxFixtureSpec {
        version_banner: "VectorWorks 186",
        format_version: 186,
        compression: 0,
        doc_header_override: Some(&doc),
        body_bytes: &records,
        ..VwxFixtureSpec::default()
    });
    let decoded = VwxCodec
        .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
        .unwrap();
    let ir = decoded.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition must exist");
    assert_eq!(root.bodies.len(), 1);
    assert_eq!(root.bodies[0], ir.geometry.bodies[0].id);
}
