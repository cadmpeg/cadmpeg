// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `DgnCodec` V7 and V8 detection, inspection, decode, and losses.

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::DgnLossCode;
use crate::test_support::{
    build_cfb, build_ole_property_set, build_v7_element, build_v7_tcb, build_v8_header_stream,
    f64_to_vax_d_float, synthetic_v7_document, synthetic_v8_document, vt_cf_dib, vt_i2,
    zlib_compress, CfbNode,
};
use crate::v7::vax_d_float_to_f64;
use crate::DgnCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &DecodePolicy::default(),
    )
    .expect("context");
    DgnCodec.detect(&ctx, root).expect("detect")
}

fn decode_bytes(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    DgnCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

#[test]
fn vax_d_float_round_trips_zero_positive_and_negative_values() {
    for expected in [0.0, 1.0, -1.0, 10_000.0, -20_000.5, 2_147_483_648.0] {
        let encoded = f64_to_vax_d_float(expected);
        let decoded = vax_d_float_to_f64(&encoded, 0).expect("decodes");
        assert_eq!(decoded, expected);
    }
    let reserved = [0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    assert_eq!(vax_d_float_to_f64(&reserved, 0), None);
}

#[test]
fn detects_v7_and_v8_and_rejects_other_cfb_cad_formats() {
    assert_eq!(
        detect_bytes(&synthetic_v7_document(false, true)),
        Confidence::High
    );
    assert_eq!(
        detect_bytes(&synthetic_v7_document(true, true)),
        Confidence::High
    );
    assert_eq!(detect_bytes(&synthetic_v8_document(true)), Confidence::High);

    assert_eq!(detect_bytes(b""), Confidence::No);
    assert_eq!(detect_bytes(b"not a dgn file"), Confidence::No);
    assert_eq!(
        detect_bytes(&cadmpeg_test_support::compound::compound_fixture()),
        Confidence::No
    );

    let collisions: &[(&str, &[CfbNode<'_>])] = &[
        (
            "SolidWorks",
            &[
                CfbNode::stream("Contents", b"x"),
                CfbNode::stream("Header2", b"y"),
            ],
        ),
        (
            "Inventor",
            &[
                CfbNode::storage("RSeStorage", vec![]),
                CfbNode::stream("UFRxDoc", b"y"),
            ],
        ),
        (
            "Revit",
            &[
                CfbNode::stream("BasicFileInfo", b"x"),
                CfbNode::stream("RevitPreview4.0", b"y"),
            ],
        ),
        (
            "CATIA",
            &[
                CfbNode::stream("CATSummaryInformation", b"x"),
                CfbNode::stream("CATProjectFlags", b"y"),
            ],
        ),
        (
            "SolidEdge",
            &[
                CfbNode::stream("BuildVersions", b"x"),
                CfbNode::stream("Header", b"y"),
            ],
        ),
        (
            "IronCAD",
            &[
                CfbNode::stream("SceneStream", b"x"),
                CfbNode::stream("Contents", b"y"),
            ],
        ),
        (
            "Alibre",
            &[
                CfbNode::stream("AlibreDesign", b"x"),
                CfbNode::stream("Model", b"y"),
            ],
        ),
        ("DgnSoloH", &[CfbNode::stream("Dgn~H", b"x")]),
    ];
    for (label, nodes) in collisions {
        let bytes = build_cfb(nodes);
        assert_eq!(detect_bytes(&bytes), Confidence::No, "{label} collided");
        let err = DgnCodec
            .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
            .expect_err("forced inspect must refuse non-DGN CFB");
        assert!(matches!(err, CodecError::WrongFormat(_)), "{label}");
    }
}

#[test]
fn decodes_v7_tcb_metadata_element_counts_and_losses() {
    let bytes = synthetic_v7_document(true, true);
    let summary = DgnCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dgn:v7"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::Metadata));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.role == ContainerRole::ModelData));

    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    let attr = |key: &str| source.attributes.get(key).map(String::as_str);
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dgn:v7"
    );
    assert_eq!(attr("dgn.version"), Some("v7"));
    assert_eq!(attr("dgn.v7.dimension"), Some("3"));
    assert_eq!(attr("dgn.v7.sub_per_master"), Some("10"));
    assert_eq!(attr("dgn.v7.uor_per_sub"), Some("1000"));
    assert_eq!(attr("dgn.v7.master_unit"), Some("mu"));
    assert_eq!(attr("dgn.v7.sub_unit"), Some("su"));
    assert_eq!(attr("dgn.v7.global_origin_uor"), Some("10000,-20000,0"));
    assert_eq!(attr("dgn.v7.global_origin_master"), Some("1,-2,0"));
    assert_eq!(attr("dgn.v7.element_count"), Some("5"));
    assert_eq!(attr("dgn.v7.graphic_element_count"), Some("2"));
    assert_eq!(attr("dgn.v7.deleted_element_count"), Some("1"));
    assert_eq!(attr("dgn.v7.color_table_present"), Some("true"));
    assert_eq!(attr("dgn.v7.has_eof_sentinel"), Some("true"));

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| DgnLossCode::ElementsPending.matches(loss)));
    assert!(!losses
        .iter()
        .any(|loss| DgnLossCode::ContainerNoncanonical.matches(loss)));

    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
}

#[test]
fn v7_reports_missing_eof_and_truncated_tail_as_noncanonical() {
    let no_eof = synthetic_v7_document(false, false);
    let decoded = decode_bytes(&no_eof, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::ContainerNoncanonical.matches(loss)));

    let mut truncated = build_v7_tcb(false, 10, 1000, *b"ft", *b"in", [0.0, 0.0, 0.0]);
    truncated.extend_from_slice(&[0x02, 0x03, 0x18, 0x00, 0x00, 0x00]);
    let decoded_trunc = decode_bytes(&truncated, DecodeDepth::Design);
    assert!(decoded_trunc
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::ContainerNoncanonical.matches(loss)));
}

#[test]
fn decodes_v8_headers_models_ole_summary_preview_and_losses() {
    let bytes = synthetic_v8_document(true);
    let summary = DgnCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "dgn:v8"
    );

    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    let attr = |key: &str| source.attributes.get(key).map(String::as_str);
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dgn:v8"
    );
    assert_eq!(attr("dgn.version"), Some("v8"));
    assert_eq!(attr("dgn.v8.header_bytes"), Some("336"));
    assert_eq!(attr("dgn.v8.manifest_bytes"), Some("8"));
    assert_eq!(attr("dgn.v8.model_count"), Some("1"));
    assert_eq!(attr("dgn.v8.model_names"), Some("Default"));
    assert_eq!(attr("dgn.v8.model_descriptions"), Some("Primary model"));
    assert_eq!(attr("dgn.v8.master_unit"), Some("m"));
    assert_eq!(attr("dgn.v8.sub_unit"), Some("mm"));
    assert_eq!(attr("dgn.summary.title"), Some("Sample Design"));
    assert_eq!(attr("dgn.summary.author"), Some("Test Author"));
    assert_eq!(attr("dgn.summary.creating_app"), Some("Test App 1.0"));
    assert_eq!(attr("dgn.summary.company"), Some("Example Corp"));

    assert_eq!(decoded.ir().model.assets.len(), 1);
    let asset = &decoded.ir().model.assets[0];
    assert_eq!(
        asset.media_type.as_ref().map(NonBlankString::as_str),
        Some("image/bmp")
    );
    let AssetContent::Embedded { data } = &asset.content else {
        panic!("expected embedded preview asset");
    };
    assert!(data.as_bytes().starts_with(b"BM"));
    assert_eq!(decoded.ir().model.product_definitions.len(), 1);

    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| DgnLossCode::ElementsPending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| DgnLossCode::ModelMetadataPending.matches(loss)));

    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
}

#[test]
fn v8_reports_unreadable_metadata_and_preview_without_failing_decode() {
    let bytes = build_cfb(&[
        CfbNode::stream("Dgn~H", b"not zlib at all"),
        CfbNode::stream("Dgn~Mf", b"bad"),
        CfbNode::storage(
            "Dgn-Md",
            vec![CfbNode::storage(
                "#000000",
                vec![CfbNode::stream("Dgn~Mh", b"corrupt")],
            )],
        ),
        CfbNode::stream("\u{5}SummaryInformation", b"not a property set"),
    ]);
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::MetadataUnreadable.matches(loss)));

    let bad_thumb = build_ole_property_set(
        &cadmpeg_container::property_set::SUMMARY_INFORMATION,
        &[(1, vt_i2(1200)), (17, vt_cf_dib(&[1, 2, 3, 4]))],
    );
    let bytes_bad_preview = build_cfb(&[
        CfbNode::stream("Dgn~H", &build_v8_header_stream(8)),
        CfbNode::stream("Dgn~Mf", &zlib_compress(&[0_u8; 8])),
        CfbNode::stream("\u{5}SummaryInformation", &bad_thumb),
    ]);
    let decoded_preview = decode_bytes(&bytes_bad_preview, DecodeDepth::Design);
    assert!(decoded_preview
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::PreviewUnreadable.matches(loss)));
    assert!(decoded_preview.ir().model.assets.is_empty());
}

#[test]
fn container_only_depth_skips_model_and_preview_decoding() {
    let v8 = synthetic_v8_document(true);
    let decoded = decode_bytes(&v8, DecodeDepth::Container);
    assert!(decoded.ir().model.assets.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !DgnLossCode::ElementsPending.matches(loss)));
}

#[test]
fn v8_reports_body_scan_capped_when_model_headers_exceed_bound() {
    let names: Vec<String> = (0..257).map(|i| format!("#{i:06x}")).collect();
    let model_nodes: Vec<CfbNode<'_>> = names
        .iter()
        .map(|name| CfbNode::storage(name.as_str(), vec![CfbNode::stream("Dgn~Mh", b"")]))
        .collect();
    let bytes = build_cfb(&[
        CfbNode::stream("Dgn~H", &build_v8_header_stream(8)),
        CfbNode::stream("Dgn~Mf", &zlib_compress(&[0_u8; 8])),
        CfbNode::storage("Dgn-Md", model_nodes),
    ]);
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::BodyScanCapped.matches(loss)));
}

#[test]
fn a_v8_stream_with_a_broken_chain_is_given_up_and_reported_once() {
    let mut bytes = synthetic_v8_document(true);
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "Dgn~H");
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(!losses
        .iter()
        .any(|note| DgnLossCode::ContainerNoncanonical.matches(note)));
    assert_eq!(
        losses
            .iter()
            .filter(|note| note.code.local_code() == "record.unreadable")
            .count(),
        1
    );
}

#[test]
fn truncated_prefixes_never_panic_and_part_expand_cap_preserves_v8_container() {
    use cadmpeg_core::decode::{DecodePolicy, LimitScope};

    let v8 = synthetic_v8_document(true);
    for len in [0usize, 1, 8, 64, v8.len() / 2, v8.len() - 1] {
        let slice = v8.get(..len).unwrap_or(&v8);
        let _ = DgnCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = DgnCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 8;
    let decoded = DgnCodec
        .decode(
            &mut Cursor::new(&v8),
            &DecodeOptions {
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap must not abort DGN V8 decode");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DgnLossCode::MetadataUnreadable.matches(loss)));

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = DgnCodec
        .decode(
            &mut Cursor::new(&v8),
            &DecodeOptions {
                policy: session_policy,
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
fn detects_and_decodes_v7_tcb_with_high_word0_flags() {
    let mut tcb = build_v7_tcb(true, 10, 100, *b"mm", *b"su", [0.0, 0.0, 0.0]);
    tcb[0] = 0xC8;
    let mut doc = tcb;
    doc.extend_from_slice(&build_v7_element(8, 0, false, 176));
    doc.extend_from_slice(&0xFFFF_u16.to_le_bytes());

    assert_eq!(detect_bytes(&doc), Confidence::High);
    let decoded = decode_bytes(&doc, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "dgn:v7"
    );
    assert_eq!(
        source.attributes.get("dgn.version").map(String::as_str),
        Some("v7")
    );
    assert_eq!(
        source
            .attributes
            .get("dgn.v7.dimension")
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        source
            .attributes
            .get("dgn.v7.has_eof_sentinel")
            .map(String::as_str),
        Some("true")
    );
}
