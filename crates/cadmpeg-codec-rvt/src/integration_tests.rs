// SPDX-License-Identifier: Apache-2.0
//! Integration tests for `RvtCodec` detection, inspection, decode, and loss emission.

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_ir::ContainerKind;

use crate::loss::RvtLossCode;
use crate::test_support::{
    build_basic_file_info_v14, build_cfb, build_cfb_noncanonical_chain, build_revit_preview_stream,
    minimal_png, synthetic_family_rfa, synthetic_project_rvt, CfbNode,
};
use crate::RvtCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        bytes,
        &arena,
        &DecodePolicy::default(),
    )
    .expect("context");
    RvtCodec.detect(&ctx, root).expect("detect")
}

fn decode_bytes(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    RvtCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

#[test]
fn detects_project_and_family_and_rejects_non_revit_containers() {
    assert_eq!(detect_bytes(&synthetic_project_rvt()), Confidence::High);
    assert_eq!(detect_bytes(&synthetic_family_rfa()), Confidence::High);
    assert_eq!(detect_bytes(b"not a compound file"), Confidence::No);
    assert_eq!(
        detect_bytes(&cadmpeg_test_support::compound::compound_fixture()),
        Confidence::No
    );

    // CFB holding only BasicFileInfo without any Revit companion stream is rejected.
    let solo = build_cfb(&[CfbNode::stream("BasicFileInfo", b"abc")]);
    assert_eq!(detect_bytes(&solo), Confidence::No);
    let err = RvtCodec
        .inspect(&mut Cursor::new(&solo), &InspectOptions::default())
        .expect_err("forced inspect rejects non-Revit CFB");
    assert!(matches!(err, CodecError::WrongFormat(_)));
}

#[test]
fn inspects_project_and_family_dialects_and_entry_roles() {
    let project = synthetic_project_rvt();
    let summary = RvtCodec
        .inspect(&mut Cursor::new(&project), &InspectOptions::default())
        .expect("project inspect");
    assert_eq!(summary.container_kind, ContainerKind::Cfb);
    assert_eq!(
        summary.dialects().unwrap().primary().dialect().as_str(),
        "rvt:project"
    );
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "BasicFileInfo" && e.role == ContainerRole::Metadata));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "RevitPreview4.0" && e.role == ContainerRole::PreviewImage));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "TransmissionData" && e.role == ContainerRole::ExternalReferences));
    assert!(summary
        .entries
        .iter()
        .any(|e| e.name == "Partitions/0" && e.role == ContainerRole::ModelData));

    let family = synthetic_family_rfa();
    let family_summary = RvtCodec
        .inspect(&mut Cursor::new(&family), &InspectOptions::default())
        .expect("family inspect");
    assert_eq!(
        family_summary
            .dialects()
            .unwrap()
            .primary()
            .dialect()
            .as_str(),
        "rvt:family"
    );
}

#[test]
fn decodes_project_metadata_preview_and_pending_losses() {
    let project = synthetic_project_rvt();
    let decoded = decode_bytes(&project, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "rvt:project"
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.document_kind")
            .map(String::as_str),
        Some("project")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.format_version")
            .map(String::as_str),
        Some("2023")
    );
    assert_eq!(
        source.attributes.get("rvt.title").map(String::as_str),
        Some("Sample Building")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.project_name")
            .map(String::as_str),
        Some("Sample Project")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.preview_width")
            .map(String::as_str),
        Some("128")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.external_reference_count")
            .map(String::as_str),
        Some("1")
    );

    // Embedded PNG preview asset attached and neutral validation passes.
    assert_eq!(decoded.ir().model.assets.len(), 1);
    let asset = &decoded.ir().model.assets[0];
    assert_eq!(
        asset
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/png")
    );
    assert!(matches!(asset.content, AssetContent::Embedded { .. }));
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );

    // Truthful pending losses emitted for global tables, partitions, and references.
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::GlobalTablesPending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PartitionsPending.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::ExternalReferencesPending.matches(note)));
}

#[test]
fn decodes_family_metadata_and_respects_container_depth() {
    let family = synthetic_family_rfa();
    let decoded = decode_bytes(&family, DecodeDepth::Design);
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.dialects().unwrap().primary().dialect().as_str(),
        "rvt:family"
    );
    assert_eq!(
        source.attributes.get("rvt.category").map(String::as_str),
        Some("Furniture")
    );
    assert_eq!(
        source
            .attributes
            .get("rvt.family_variation_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
    let validation = cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|note| RvtLossCode::ExternalReferencesPending.matches(note)));

    // Container-only depth skips preview and pending model losses.
    let container_only = decode_bytes(&family, DecodeDepth::Container);
    assert!(container_only.ir().model.assets.is_empty());
    assert!(container_only.report().losses.is_empty());
}

#[test]
fn emits_unreadable_losses_for_every_malformed_metadata_and_preview_stream() {
    let malformed = build_cfb(&[
        CfbNode::stream("BasicFileInfo", &[0x01, 0x00, 0x00, 0x00, 0xff]),
        CfbNode::stream("RevitPreview4.0", b"not-a-revit-preview"),
        CfbNode::stream("TransmissionData", &[0x09, 0x00, 0x00, 0x00, 0x00]),
        CfbNode::stream("ProjectInformation", b"not-a-zip"),
    ]);
    let decoded = decode_bytes(&malformed, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::BasicFileInfoUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PartAtomUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::TransmissionDataUnreadable.matches(note)));
    assert!(losses
        .iter()
        .any(|note| RvtLossCode::PreviewUnreadable.matches(note)));
    assert!(decoded.ir().model.assets.is_empty());
}

#[test]
fn a_basic_file_info_value_that_is_no_text_is_reported() {
    let mut info = 99_u32.to_le_bytes().to_vec();
    let units = "Worksharing: Central\r\nFormat: 2025\r\nAuthor: a"
        .encode_utf16()
        .chain([0xd800])
        .chain("b\r\n".encode_utf16());
    info.extend(units.flat_map(u16::to_le_bytes));
    let file = build_cfb(&[
        CfbNode::stream("BasicFileInfo", &info),
        CfbNode::stream(
            "RevitPreview4.0",
            &build_revit_preview_stream(&minimal_png(16, 16)),
        ),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &[0x09_u8; 64])]),
    ]);
    let decoded = decode_bytes(&file, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| RvtLossCode::BasicFileInfoUnreadable.matches(note)));
}

#[test]
fn emits_container_noncanonical_loss_for_unterminated_stream_chain() {
    let bfi = build_basic_file_info_v14(crate::test_support::BasicFileInfoV14 {
        format_year: "2023",
        build: "20220503_1030(x64)",
        last_save_path: "project.rvt",
        locale: "ENU",
        doc_guid: "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        doc_inc: "1",
        author: "Autodesk Revit",
        client_app: "RevitApplication",
    });
    let preview = build_revit_preview_stream(&minimal_png(16, 16));
    let big_partition = vec![0x09_u8; 4096];
    let noncanonical = build_cfb_noncanonical_chain(&[
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", &big_partition)]),
    ]);
    let decoded = decode_bytes(&noncanonical, DecodeDepth::Design);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|note| RvtLossCode::ContainerNoncanonical.matches(note)));
}

#[test]
fn decodes_synthetic_32bit_and_64bit_projects_with_levels_and_embedded_family() {
    let key = [0x11_u8; 16];
    for (release, expect_kind) in [(2020_u32, "assembly"), (2024_u32, "assembly")] {
        let doc = crate::test_support::synthetic_project_with_schema(release, Some(key));
        let decoded = decode_bytes(&doc, DecodeDepth::Design);
        let ir = decoded.ir();
        let src = ir.source.as_ref().expect("source meta");
        assert_eq!(
            src.attributes.get("rvt.element_count").map(String::as_str),
            Some("4"),
            "release {release}"
        );
        assert_eq!(
            src.attributes
                .get("rvt.record_ok_count")
                .map(String::as_str),
            Some("4"),
            "release {release}"
        );
        assert_eq!(
            src.attributes
                .get("rvt.record_err_count")
                .map(String::as_str),
            Some("0"),
            "release {release}"
        );
        assert_eq!(
            src.attributes
                .get("rvt.record_short_count")
                .map(String::as_str),
            Some("0"),
            "release {release}"
        );
        assert_eq!(
            src.attributes
                .get("rvt.family_doc_count")
                .map(String::as_str),
            Some("1"),
            "release {release}"
        );
        assert_eq!(
            src.attributes.get("rvt.level_count").map(String::as_str),
            Some("1"),
            "release {release}"
        );
        assert_eq!(
            src.attributes.get("rvt.family_count").map(String::as_str),
            Some("1"),
            "release {release}"
        );
        assert_eq!(
            src.attributes.get("rvt.type_count").map(String::as_str),
            Some("1"),
            "release {release}"
        );
        assert_eq!(
            src.attributes.get("rvt.material_count").map(String::as_str),
            Some("1"),
            "release {release}"
        );
        assert_eq!(
            src.attributes
                .get("rvt.dangling_ref_count")
                .map(String::as_str),
            Some("0"),
            "release {release}"
        );
        assert_eq!(ir.model.presentation_layers.len(), 1);
        assert_eq!(ir.model.presentation_layers[0].name, "Level 1");
        assert_eq!(ir.model.product_definitions.len(), 2);
        let root_def = ir
            .model
            .product_definitions
            .iter()
            .find(|d| d.id == crate::ids::root_definition_id())
            .expect("root product definition");
        let expected_kind = match expect_kind {
            "assembly" => cadmpeg_ir::products::ProductDefinitionKind::Assembly,
            "part" => cadmpeg_ir::products::ProductDefinitionKind::Part,
            other => panic!("unexpected kind {other}"),
        };
        assert_eq!(root_def.kind, Some(expected_kind));
        let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
        assert!(
            validation.findings.is_empty(),
            "release {release} findings: {:?}",
            validation.findings
        );
    }

    let family = crate::test_support::synthetic_family_with_schema(2024);
    let decoded = decode_bytes(&family, DecodeDepth::Design);
    let ir = decoded.ir();
    assert_eq!(
        ir.model.product_definitions[0].kind,
        Some(cadmpeg_ir::products::ProductDefinitionKind::Part)
    );
    let validation = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert!(
        validation.findings.is_empty(),
        "family findings: {:?}",
        validation.findings
    );
}

#[test]
fn rejects_unknown_schema_descriptor_and_truncated_schema() {
    let mut bad = Vec::new();
    bad.extend_from_slice(&0_u16.to_le_bytes()); // pad
    bad.extend_from_slice(&3_u16.to_le_bytes());
    bad.extend_from_slice(b"Bad");
    bad.extend_from_slice(&0_u16.to_le_bytes()); // parent
    bad.extend_from_slice(&1_u32.to_le_bytes()); // version
    bad.extend_from_slice(&1_u32.to_le_bytes()); // 1 field
    bad.extend_from_slice(&3_u32.to_le_bytes());
    bad.extend_from_slice(b"m_x");
    bad.extend_from_slice(&0x0000_00ff_u32.to_le_bytes()); // invalid base 0xff
    bad.extend_from_slice(&0_u32.to_le_bytes());
    bad.extend_from_slice(&[0_u8; 8]);
    assert!(crate::schema::parse(None, &bad).unwrap().is_err());
    assert!(crate::schema::parse(None, &[0_u8; 4]).unwrap().is_err());
}

#[test]
fn resolves_pointer_cycle_and_rejects_false_counts_and_non_finite_floats() {
    let mut sb = crate::test_support::SchemaBuilder::new(true);
    let node_tag = crate::schema::FIRST_CLASS_TAG;
    let built_tag = sb.add_class(
        "CycleNode",
        0,
        &[("m_next", 0x0e_u32 | (0x01_u32 << 8), None)],
    );
    assert_eq!(node_tag, built_tag);
    let float_tag = sb.add_class("FloatHolder", 0, &[("m_v", 7_u32, None)]);
    let vec_tag = sb.add_class(
        "VecHolder",
        0,
        &[("m_items", 0x07_u32 | (0x50_u32 << 8), None)],
    );
    let schema = crate::schema::parse(None, &sb.finish())
        .expect("no fatal")
        .expect("schema");
    let limits = crate::reader::GraphLimits::default();

    // Pointer cycle: root points to token 7 (CycleNode), token 7 points back to token 7.
    let mut cycle_body = Vec::new();
    cycle_body.extend_from_slice(&node_tag.to_le_bytes());
    cycle_body.extend_from_slice(&7_u32.to_le_bytes());
    cycle_body.extend_from_slice(&node_tag.to_le_bytes());
    cycle_body.extend_from_slice(&7_u32.to_le_bytes());
    cycle_body.extend_from_slice(&node_tag.to_le_bytes());
    let g = crate::reader::decode_graph(None, &cycle_body, &schema, None, &limits)
        .expect("no fatal")
        .expect("cycle graph decodes");
    assert!(g.is_complete());
    assert_eq!(g.objects.len(), 2);
    assert_eq!(g.edges.len(), 2);
    assert_eq!(g.edges[1].target, 1);

    // False container count exceeding cap is rejected without excessive allocation.
    let mut false_cnt = Vec::new();
    false_cnt.extend_from_slice(&vec_tag.to_le_bytes());
    false_cnt.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(
        crate::reader::decode_graph(None, &false_cnt, &schema, None, &limits).expect("no fatal"),
        Err(crate::reader::ReadError::BudgetExceeded(_))
    ));

    // Non-finite f64 is rejected.
    let mut nan_body = Vec::new();
    nan_body.extend_from_slice(&float_tag.to_le_bytes());
    nan_body.extend_from_slice(&f64::NAN.to_le_bytes());
    assert!(matches!(
        crate::reader::decode_graph(None, &nan_body, &schema, None, &limits).expect("no fatal"),
        Err(crate::reader::ReadError::Malformed(_))
    ));

    // Trailing unconsumed bytes are reported explicitly via is_complete() == false.
    let mut short_body = Vec::new();
    short_body.extend_from_slice(&float_tag.to_le_bytes());
    short_body.extend_from_slice(&1.5_f64.to_le_bytes());
    short_body.extend_from_slice(&[0xde, 0xad]);
    let sg = crate::reader::decode_graph(None, &short_body, &schema, None, &limits)
        .expect("no fatal")
        .expect("short graph");
    assert!(!sg.is_complete());
    assert_eq!(sg.total_bytes - sg.consumed_bytes, 2);
}

#[test]
fn tiny_zero_field_array_hits_proportional_graph_limit_and_charges_budget() {
    let mut sb = crate::test_support::SchemaBuilder::new(true);
    let empty_tag = sb.add_class("Empty", 0, &[]);
    let holder_tag = sb.add_class(
        "Holder",
        0,
        &[("m_items", 0x0e_u32 | (0x50_u32 << 8), Some(empty_tag))],
    );
    let schema = crate::schema::parse(None, &sb.finish()).unwrap().unwrap();
    let mut body = Vec::new();
    body.extend_from_slice(&holder_tag.to_le_bytes());
    body.extend_from_slice(&1000_u32.to_le_bytes()); // 1000 zero-byte Empty items in 6-byte body
    let limits = crate::reader::GraphLimits::for_body_len(body.len());
    assert_eq!(limits.values, 256);
    assert!(matches!(
        crate::reader::decode_graph(None, &body, &schema, None, &limits).unwrap(),
        Err(crate::reader::ReadError::BudgetExceeded(_))
    ));

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::default();
    policy.limits.max_retained_bytes = 64;
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let err = crate::reader::decode_graph(Some(&ctx), &body, &schema, None, &limits)
        .expect_err("budget refusal");
    assert!(matches!(err, CodecError::ResourceLimit(_)), "got {err:?}");
}

#[test]
fn resolves_token_backrefs_and_graph_traversal_helpers() {
    let mut sb = crate::test_support::SchemaBuilder::new(true);
    let node_tag = sb.add_class(
        "TokNode",
        0,
        &[("m_next", 0x0e_u32 | (0x01_u32 << 8), None)],
    );
    let schema = crate::schema::parse(None, &sb.finish())
        .expect("no fatal")
        .expect("schema");
    let limits = crate::reader::GraphLimits::default();
    let mut body = Vec::new();
    body.extend_from_slice(&node_tag.to_le_bytes());
    body.extend_from_slice(&42_u32.to_le_bytes());
    body.extend_from_slice(&node_tag.to_le_bytes());
    body.extend_from_slice(&0_u32.to_le_bytes());
    let g = crate::reader::decode_graph(None, &body, &schema, None, &limits)
        .expect("no fatal")
        .expect("graph decodes");
    assert_eq!(
        g.by_token_where(42, |o| o.class_name.as_ref() == "TokNode"),
        Some(1)
    );
    assert_eq!(g.objects_of_class("TokNode").count(), 2);
    assert_eq!(g.outgoing(0).count(), 1);
    let ptr_off = g.edges[0].pointer_offset;
    assert_eq!(g.follow_offset(0, ptr_off), Some(1));
}

#[test]
fn decode_graph_without_context_refuses_malformed_utf16le() {
    let mut sb = crate::test_support::SchemaBuilder::new(true);
    let str_tag = sb.add_class(
        "StrNode",
        0,
        &[("m_text", 0x08_u32 | (0x60_u32 << 8), None)],
    );
    let schema = crate::schema::parse(None, &sb.finish())
        .expect("no fatal")
        .expect("schema");
    let mut body = Vec::new();
    body.extend_from_slice(&str_tag.to_le_bytes());
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.extend_from_slice(&0xd800_u16.to_le_bytes());
    let limits = crate::reader::GraphLimits::default();
    let err = crate::reader::decode_graph(None, &body, &schema, None, &limits)
        .expect("no fatal")
        .expect_err("unpaired surrogate without context must fail");
    assert!(matches!(err, crate::reader::ReadError::Malformed(_)));
}

#[test]
fn decode_graph_without_context_accepts_empty_and_valid_utf16le() {
    let mut sb = crate::test_support::SchemaBuilder::new(true);
    let str_tag = sb.add_class(
        "StrNode",
        0,
        &[("m_text", 0x08_u32 | (0x60_u32 << 8), None)],
    );
    let schema = crate::schema::parse(None, &sb.finish())
        .expect("no fatal")
        .expect("schema");
    let limits = crate::reader::GraphLimits::default();
    for text in ["", "ok"] {
        let units: Vec<u16> = text.encode_utf16().collect();
        let mut body = Vec::new();
        body.extend_from_slice(&str_tag.to_le_bytes());
        body.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for u in units {
            body.extend_from_slice(&u.to_le_bytes());
        }
        let g = crate::reader::decode_graph(None, &body, &schema, None, &limits)
            .expect("no fatal")
            .expect("valid UTF-16LE decodes cleanly");
        assert_eq!(g.objects.len(), 1);
    }
}

mod release_e2e_tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use crate::loss::RvtLossCode;
    use crate::release::archive::ARCHIVE_MAGIC;
    use crate::test_support::{
        build_basic_file_info_v10, build_cfb, build_part_atom_xml, build_project_information_zip,
        gzip_encode, CfbNode, SchemaBuilder,
    };
    use crate::RvtCodec;

    fn decode_doc(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
        let options = DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        };
        RvtCodec
            .decode(&mut Cursor::new(bytes), &options)
            .expect("decode returns Ok")
    }

    fn push_len_u16(out: &mut Vec<u8>, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
        for u in units {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn push_u16_line(out: &mut Vec<u8>, s: &str) {
        for u in s.encode_utf16() {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(b"\r\x00\n\x00");
    }

    fn build_bfi_v6(build: &str, last_save_path: &str, locale: &str) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&6_u32.to_le_bytes());
        out.push(0); // workshared
        out.push(0); // central flag
        push_len_u16(&mut out, "");
        push_len_u16(&mut out, "");
        push_len_u16(&mut out, build);
        push_len_u16(&mut out, last_save_path);
        out.extend_from_slice(&3_u32.to_le_bytes());
        out.push(0); // spark
        push_len_u16(&mut out, "00000000-0000-0000-0000-000000000000");
        push_len_u16(&mut out, locale);
        out.extend_from_slice(b"\r\n");
        // Intentionally odd-aligned text line matching Revit 2013 v6 layout.
        out.push(0);
        push_u16_line(&mut out, "Worksharing: Not enabled");
        push_u16_line(&mut out, &format!("Revit Build: {build}"));
        push_u16_line(&mut out, &format!("Last Save Path: {last_save_path}"));
        push_u16_line(&mut out, &format!("Locale when saved: {locale}"));
        out
    }

    fn build_legacy_contents(version: u32, payload: &[u8], flip_crc: bool) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&ARCHIVE_MAGIC.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
        out.extend_from_slice(&1_u32.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes()); // prefix_len = 0
        if version < 0x1c {
            // 66-byte legacy primitive-size table (8 + 32 + 26).
            out.extend_from_slice(&[0_u8; 66]);
        }
        out.extend_from_slice(&ARCHIVE_MAGIC.to_le_bytes());
        out.extend_from_slice(&0_u32.to_le_bytes());
        let mut gz = gzip_encode(payload);
        if flip_crc {
            let crc_at = gz.len() - 8;
            gz[crc_at] ^= 0xff;
        }
        out.extend_from_slice(&gz);
        out
    }

    fn build_partition_table_stream(name: &str) -> Vec<u8> {
        let mut raw = Vec::new();
        raw.extend_from_slice(&200_u16.to_le_bytes());
        raw.extend_from_slice(&1_u32.to_le_bytes());
        raw.extend_from_slice(&1_u32.to_le_bytes()); // declared_count = 1
        raw.extend_from_slice(&[0x11_u8; 16]); // guid
        raw.extend_from_slice(&[0_u8; 21]); // 5 u32 + 1 flag byte
        push_len_u16(&mut raw, name);
        raw.extend_from_slice(&[0_u8; 20]);
        let mut out = vec![0_u8; 8];
        out.extend_from_slice(&gzip_encode(&raw));
        out
    }

    fn build_history_with_proj_guid(hist_tag: u16, proj_guid: [u8; 16], term: u8) -> Vec<u8> {
        let mut raw = vec![0_u8; 0x6a + 4 + 4 + 17];
        raw[0..2].copy_from_slice(&hist_tag.to_le_bytes());
        raw[0x0e..0x12].copy_from_slice(&1_u32.to_le_bytes());
        for off in [0x16_usize, 0x26, 0x36, 0x56] {
            raw[off..off + 16].copy_from_slice(&proj_guid);
        }
        raw[0x66..0x6a].copy_from_slice(&1_u32.to_le_bytes()); // 1 skipped u32
        let list_at = 0x6e;
        raw[list_at..list_at + 4].copy_from_slice(&1_u32.to_le_bytes());
        raw[list_at + 4 + 16] = term;
        let mut out = vec![0_u8; 8];
        out.extend_from_slice(&gzip_encode(&raw));
        out
    }

    fn build_minimal_schema(guid_lists: bool, with_segment_marker: bool) -> (Vec<u8>, u16, u16) {
        let mut sb = SchemaBuilder::new(guid_lists);
        let elem_id = sb.add_class("ElementId", 0, &[("m_value", 0x0000_0004, None)]);
        let elem_rec = sb.add_class(
            "ElemRec",
            0,
            &[
                ("m_id", 0x0000_000e, Some(elem_id)),
                ("m_OwningElementId", 0x0000_000e, Some(elem_id)),
                ("m_partitionId", 0x0000_0004, None),
            ],
        );
        let elem_table = sb.add_class(
            "ElemTable",
            0,
            &[("m_elemArr", 0x0000_500e, Some(elem_rec))],
        );
        let hist = sb.add_class("DocumentHistory", 0, &[]);
        let _ = sb.add_class("Element", 0, &[]);
        if with_segment_marker {
            let _ = sb.add_class("SegmentMarker", 0, &[]);
            let _ = sb.add_class("SegmentCheckback", 0, &[]);
        }
        (sb.finish(), hist, elem_table)
    }

    #[test]
    fn decodes_synthetic_2013_family_with_v6_bfi_and_legacy_contents() {
        let bfi = build_bfi_v6(
            "Autodesk Revit Architecture 2013",
            "C:\\work\\door.rfa",
            "ENU",
        );
        let part_atom = build_part_atom_xml("Legacy Door", "Doors", "2013", Some(1));
        let (schema_raw, hist_tag, _) = build_minimal_schema(false, true);
        let formats = gzip_encode(&schema_raw);
        let proj_guid = [
            0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0x00,
            0xee, 0xff,
        ];
        let history = build_history_with_proj_guid(hist_tag, proj_guid, 0x1e);
        let part_table = build_partition_table_stream("Workset1");
        let contents = build_legacy_contents(0x18, b"\x59\x05\x00\x00\x00\x00", false);
        let part = [7_u8, 0, 0, 0, 0, 0, 0, 0];

        let doc = build_cfb(&[
            CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
            CfbNode::storage(
                "Global",
                vec![
                    CfbNode::stream("History", &history),
                    CfbNode::stream("PartitionTable", &part_table),
                ],
            ),
            CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
            CfbNode::stream("BasicFileInfo", &bfi),
            CfbNode::stream("Contents", &contents),
            CfbNode::stream("PartAtom", &part_atom),
        ]);

        let decoded = decode_doc(&doc);
        let attrs = &decoded
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .attributes;
        assert_eq!(
            attrs.get("rvt.document_kind").map(String::as_str),
            Some("family")
        );
        assert_eq!(
            attrs.get("rvt.release_era").map(String::as_str),
            Some("tagged_segments_32")
        );
        assert_eq!(
            attrs
                .get("rvt.contents_archive_version")
                .map(String::as_str),
            Some("24")
        );
        assert_eq!(
            attrs.get("rvt.partition_table_count").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            attrs.get("rvt.history_episode_count").map(String::as_str),
            Some("1")
        );
        assert!(attrs.contains_key("rvt.project_guid"));
    }

    #[test]
    fn detects_2008_and_2011_eras_without_segment_marker() {
        let (schema_raw, _, _) = build_minimal_schema(false, false);
        let formats = gzip_encode(&schema_raw);
        let proj_info = build_project_information_zip("Old Project", "2008", "Old", "1");

        for (build, h0, expected_era) in [
            ("20070321_1900", 4_u32, "single_member_no_ids"),
            ("20100326_1700", 6_u32, "tagless_segments"),
        ] {
            let bfi = build_bfi_v6(build, "C:\\old\\model.rvt", "ENU");
            let mut part = Vec::new();
            part.extend_from_slice(&h0.to_le_bytes());
            part.extend_from_slice(&0_u32.to_le_bytes());
            let doc = build_cfb(&[
                CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
                CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
                CfbNode::stream("BasicFileInfo", &bfi),
                CfbNode::stream("ProjectInformation", &proj_info),
            ]);
            let decoded = decode_doc(&doc);
            let attrs = &decoded
                .ir()
                .source
                .as_ref()
                .expect("source meta")
                .attributes;
            assert_eq!(
                attrs.get("rvt.release_era").map(String::as_str),
                Some(expected_era),
                "build {build} h0 {h0}"
            );
        }
    }

    #[test]
    fn reports_extension_mismatch_for_family_with_rvt_path() {
        let bfi = build_basic_file_info_v10(
            "Autodesk Revit 2016 (Build: 20150220_1215(x64))",
            "C:\\wrong\\should_be_rfa.rvt",
            "ENU",
            "5062665a-0adc-4989-9c79-ce906cd5b5d7",
            "1",
        );
        let part_atom = build_part_atom_xml("Wrong Ext Family", "Doors", "2016", Some(1));
        let doc = build_cfb(&[
            CfbNode::stream("BasicFileInfo", &bfi),
            CfbNode::stream("PartAtom", &part_atom),
        ]);
        let decoded = decode_doc(&doc);
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|n| RvtLossCode::ExtensionMismatch.matches(n)));
    }

    #[test]
    fn recovers_past_bad_contents_crc_and_corrupt_partition_member() {
        let bfi = build_basic_file_info_v10(
            "Autodesk Revit 2018 (Build: 20170223_1515(x64))",
            "C:\\work\\damaged.rvt",
            "ENU",
            "5062665a-0adc-4989-9c79-ce906cd5b5d7",
            "1",
        );
        let proj_info = build_project_information_zip("Damaged", "2018", "Test", "1");
        let (schema_raw, _, _) = build_minimal_schema(true, true);
        let formats = gzip_encode(&schema_raw);
        let bad_contents = build_legacy_contents(0x1a, b"\x59\x05\x00\x00", true);
        let mut part = vec![8_u8, 0, 0, 0, 0, 0, 0, 0];
        // Truncated bogus segment header followed by a corrupt gzip member and an intact one.
        part.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        part.extend_from_slice(&gzip_encode(b"intact-member-before-damage"));
        part.extend_from_slice(&[0x1f, 0x8b, 0x08, 0x00, 0, 0, 0, 0, 0, 0, 0xee, 0xff, 0xaa]);

        let doc = build_cfb(&[
            CfbNode::storage("Formats", vec![CfbNode::stream("Latest", &formats)]),
            CfbNode::storage("Partitions", vec![CfbNode::stream("0", &part)]),
            CfbNode::stream("BasicFileInfo", &bfi),
            CfbNode::stream("Contents", &bad_contents),
            CfbNode::stream("ProjectInformation", &proj_info),
        ]);

        let decoded = decode_doc(&doc);
        let losses = &decoded.report().losses;
        assert!(losses
            .iter()
            .any(|n| RvtLossCode::MemberChecksumMismatch.matches(n)));
        assert!(losses
            .iter()
            .any(|n| RvtLossCode::PartitionUnreadable.matches(n)));
        assert!(losses
            .iter()
            .any(|n| RvtLossCode::MemberInflateFailed.matches(n)));
        let attrs = &decoded
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .attributes;
        assert_eq!(
            attrs.get("rvt.release_era").map(String::as_str),
            Some("tagged_segments_32")
        );
    }
}

#[test]
fn a_stream_with_a_broken_chain_is_given_up_and_reported_once() {
    let preview = build_revit_preview_stream(&minimal_png(16, 16));
    let mut bytes = build_cfb(&[
        CfbNode::stream("BasicFileInfo", b"abc"),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", b"abc")]),
    ]);
    cadmpeg_test_support::compound::break_stream_chain(&mut bytes, "BasicFileInfo");
    let decoded = decode_bytes(&bytes, DecodeDepth::Design);
    let losses = &decoded.report().losses;
    assert!(!losses
        .iter()
        .any(|note| RvtLossCode::ContainerNoncanonical.matches(note)));
    assert_eq!(
        losses
            .iter()
            .filter(|note| note.code.local_code() == "record.unreadable")
            .count(),
        1
    );
    let summary = RvtCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect");
    assert!(!summary
        .losses
        .iter()
        .any(|note| RvtLossCode::ContainerNoncanonical.matches(note)));
}

#[test]
fn truncated_rvt_inputs_never_panic() {
    let preview = build_revit_preview_stream(&minimal_png(8, 8));
    let sample = build_cfb(&[
        CfbNode::stream("BasicFileInfo", b"abc"),
        CfbNode::stream("RevitPreview4.0", &preview),
        CfbNode::storage("Partitions", vec![CfbNode::stream("0", b"abc")]),
    ]);
    let len = sample.len();
    for cut in [0, 1, 16, len / 2, len.saturating_sub(1)] {
        let slice = &sample[..cut.min(len)];
        if let Err(err) = RvtCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default()) {
            assert!(!err.to_string().is_empty());
        }
        if let Err(err) = RvtCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default()) {
            assert!(!err.to_string().is_empty());
        }
    }
}

#[test]
fn part_scoped_expand_refusal_keeps_rvt_metadata_and_session_alive() {
    let bfi = crate::test_support::build_basic_file_info_v10(
        "Autodesk Revit 2018 (Build: 20170223_1515(x64))",
        "C:\\work\\cap.rvt",
        "ENU",
        "5062665a-0adc-4989-9c79-ce906cd5b5d7",
        "1",
    );
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 0;
    let doc = build_cfb(&[
        CfbNode::stream("BasicFileInfo", &bfi),
        CfbNode::storage(
            "Formats",
            vec![CfbNode::stream(
                "Latest",
                &[
                    0x1f, 0x8b, 0x08, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0,
                ],
            )],
        ),
        CfbNode::storage(
            "Partitions",
            vec![CfbNode::stream("0", &[8, 0, 0, 0, 0, 0, 0, 0])],
        ),
    ]);
    let options = DecodeOptions {
        policy,
        ..DecodeOptions::default()
    };
    let decoded = RvtCodec
        .decode(&mut Cursor::new(&doc), &options)
        .expect("zero per-expand cap must not abort RVT metadata decode");
    let attrs = &decoded
        .ir()
        .source
        .as_ref()
        .expect("source meta")
        .attributes;
    assert_eq!(
        attrs.get("rvt.format_version").map(String::as_str),
        Some("2018")
    );
}
