// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for `cadmpeg-codec-cgr`.

use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions, WholeInput};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::ContainerKind;

use crate::loss::CgrLossCode;
use crate::test_support::{
    aux_child, bagrep_node, bagrep_tree, build_property_sets, build_v5_container, finjpl_segment,
    minimal_jpeg_stream, nested_bagrep_child, rep3d_child, simple_cgr, storage_property_block,
    StreamSpec,
};
use crate::CgrCodec;

fn detect_bytes(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("ctx");
    let confidence = CgrCodec.detect(&ctx, view).expect("detect");
    ctx.finish_session().expect("session");
    confidence
}

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    CgrCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn attr<'a>(decoded: &'a DecodeResult, key: &str) -> Option<&'a str> {
    decoded
        .ir()
        .source
        .as_ref()?
        .attributes
        .iter()
        .find(|(k, _)| k.as_str() == key)
        .map(|(_, v)| v.as_str())
}

#[test]
fn detects_standalone_cgr_and_rejects_part_or_non_v5() {
    let cgr = simple_cgr(b"opaque-scene-graph");
    assert_eq!(detect_bytes(&cgr), Confidence::High);

    let arena = DecodeArena::new();
    let (ctx, view) =
        DecodeContext::from_root_bytes(&cgr, &arena, &DecodePolicy::default()).expect("ctx");
    let whole = WholeInput::of_source(view, &mut Cursor::new(cgr.as_slice()))
        .expect("whole")
        .expect("present");
    assert_eq!(
        CgrCodec.detect_whole(&ctx, whole).expect("detect_whole"),
        Confidence::High
    );
    ctx.finish_session().expect("session");

    let with_data = build_v5_container(
        &[
            StreamSpec::single("Data", b"decl"),
            StreamSpec::single("SceneGraph", b"sg"),
        ],
        &[],
        0xff,
        true,
        &[],
    );
    assert_eq!(detect_bytes(&with_data), Confidence::No);

    let with_mds = build_v5_container(
        &[
            StreamSpec::single("MainDataStream", b"mds"),
            StreamSpec::single("SceneGraph", b"sg"),
        ],
        &[],
        0xff,
        true,
        &[],
    );
    assert_eq!(detect_bytes(&with_mds), Confidence::No);

    assert_eq!(detect_bytes(b"not a v5 file"), Confidence::No);
    assert_eq!(detect_bytes(b"V5_CFV2\0truncated"), Confidence::No);
}

#[test]
fn refuses_non_v5_input_on_forced_inspect_and_decode() {
    let err = CgrCodec
        .inspect(&mut Cursor::new(b"plain text"), &InspectOptions::default())
        .expect_err("wrong format");
    assert!(matches!(err, CodecError::WrongFormat(_)));

    let err = CgrCodec
        .decode(&mut Cursor::new(b"plain text"), &DecodeOptions::default())
        .expect_err("wrong format");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn inspects_and_decodes_opaque_zlib_cgr_deterministically() {
    let payload = [0x78, 0x9c, 0x01, 0x02, 0x03, 0x04];
    let cgr = simple_cgr(&payload);
    let summary = CgrCodec
        .inspect(&mut Cursor::new(cgr.as_slice()), &InspectOptions::default())
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::V5Cfv2);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "cgr:v5-cfv2"
    );
    assert_eq!(summary.entries.len(), 2);
    assert_eq!(summary.entries[0].role, ContainerRole::Metadata);
    assert_eq!(summary.entries[1].role, ContainerRole::ModelData);

    let decoded_a = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode a");
    let decoded_b = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode b");
    assert_eq!(decoded_a.ir().source, decoded_b.ir().source);
    assert_eq!(
        attr(&decoded_a, "cgr.scene_graph.zlib_header"),
        Some("true")
    );
    assert_eq!(
        attr(&decoded_a, "cgr.scene_graph.header_hex"),
        Some("789c01020304")
    );
    assert_eq!(attr(&decoded_a, "cgr.stream_count"), Some("2"));
    assert!(decoded_a
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::SceneGraphPending.matches(l)));
}

#[test]
fn decodes_nested_v5_scene_graph_and_legacy_descriptor() {
    let inner = build_v5_container(
        &[StreamSpec::single("MeshStream", b"mesh-bytes")],
        &[],
        0xff,
        true,
        &[],
    );
    let cgr = build_v5_container(
        &[
            StreamSpec::legacy("Header", b"hdr"),
            StreamSpec::single("SceneGraph", &inner),
        ],
        &[],
        0xff,
        true,
        &[],
    );
    let decoded = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "cgr:v5-cfv2-nested"
    );
    assert_eq!(
        attr(&decoded, "cgr.scene_graph.nested_stream_count"),
        Some("1")
    );
    assert_eq!(
        attr(&decoded, "cgr.scene_graph.nested_streams"),
        Some("MeshStream")
    );
}

#[test]
fn decodes_bagrep_scene_tree_and_caps_excessive_depth() {
    let child_visible = nested_bagrep_child(&bagrep_node(
        true,
        true,
        &[rep3d_child(b"geometry-span"), aux_child(b"aux-span")],
    ));
    let child_hidden = nested_bagrep_child(&bagrep_node(false, false, &[]));
    let root = bagrep_node(false, true, &[child_visible, child_hidden]);
    let cgr = simple_cgr(&bagrep_tree(&root));
    let decoded = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "cgr:v5-cfv2-bagrep"
    );
    assert_eq!(attr(&decoded, "cgr.scene_graph.bagrep_nodes"), Some("3"));
    assert_eq!(attr(&decoded, "cgr.scene_graph.visible_nodes"), Some("2"));
    assert_eq!(attr(&decoded, "cgr.scene_graph.hidden_nodes"), Some("1"));
    assert_eq!(attr(&decoded, "cgr.scene_graph.rep3d_spans"), Some("1"));
    assert_eq!(attr(&decoded, "cgr.scene_graph.auxiliary_spans"), Some("1"));
    assert_eq!(attr(&decoded, "cgr.scene_graph.complete"), Some("true"));

    let mut deep = bagrep_node(false, true, &[]);
    for _ in 0..68 {
        deep = bagrep_node(false, true, &[nested_bagrep_child(&deep)]);
    }
    let deep_cgr = simple_cgr(&bagrep_tree(&deep));
    let deep_decoded = CgrCodec
        .decode(
            &mut Cursor::new(deep_cgr.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("decode deep");
    assert!(deep_decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::BodyScanCapped.matches(l)));
}

#[test]
fn decodes_metadata_preview_and_storage_properties_and_reports_controls() {
    let last_save =
        b"<Version>5</Version><Release>27</Release><ServicePack>2</ServicePack><HotFix>1</HotFix><BuildDate>2020-01-01</BuildDate>";
    let author = b"Author\x07Name";
    let ts = 1_700_000_000_u32.to_le_bytes();
    let props = build_property_sets(
        false,
        &[
            ("CATPreview", &[]),
            (
                "CATSummaryInformation",
                &[
                    ("LastSaveVersion", 14, last_save),
                    ("Author", 14, author),
                    ("OMBDocument_0001", 3, &ts),
                ],
            ),
            ("CATUserProperties", &[("Tag", 14, b"value")]),
        ],
    );
    let preview = minimal_jpeg_stream(64, 48, 3);
    let mut project_body = storage_property_block("SyntheticDoc.cgr", true);
    project_body.extend_from_slice(&storage_property_block("SyntheticRef.CATPart", false));
    let preamble = finjpl_segment(0x0101_0001, "CATProjectFlags", &project_body);
    let cgr = build_v5_container(
        &[
            StreamSpec::single("SceneGraph", b"sg"),
            StreamSpec::single("CATPropertySets", &props),
            StreamSpec::single("CATPreview", &preview),
        ],
        &preamble,
        0xff,
        true,
        &[],
    );
    let decoded = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode");
    assert_eq!(
        attr(&decoded, "cgr.last_save_version"),
        Some("V5R27 SP2 HF1")
    );
    assert_eq!(attr(&decoded, "cgr.author"), Some("AuthorName"));
    assert_eq!(attr(&decoded, "cgr.saved_unix_seconds"), Some("1700000000"));
    assert_eq!(attr(&decoded, "cgr.user_property_count"), Some("1"));
    assert_eq!(attr(&decoded, "cgr.preview.width"), Some("64"));
    assert_eq!(attr(&decoded, "cgr.preview.height"), Some("48"));
    assert_eq!(attr(&decoded, "cgr.preview.components"), Some("3"));
    assert_eq!(
        attr(&decoded, "cgr.document_name"),
        Some("SyntheticDoc.cgr")
    );
    assert_eq!(attr(&decoded, "cgr.external_reference_count"), Some("1"));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::MetadataHeaderControlsOmitted.matches(l)));
}

#[test]
fn reports_noncanonical_directory_unknown_and_conflicting_metadata() {
    let truncated = b"V5_CFV2\0\x00\x00\x00\x40\x00\x00\x00\x20";
    let decoded = CgrCodec
        .decode(
            &mut Cursor::new(truncated.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("recover truncated");
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialect()
            .expect("dialect")
            .dialect()
            .as_str(),
        "cgr:unknown"
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::ContainerNoncanonical.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::DirectoryUnreadable.matches(l)));

    let props_a = build_property_sets(
        true,
        &[("CATSummaryInformation", &[("Author", 14, b"WriterOne")])],
    );
    let props_b = build_property_sets(
        true,
        &[("CATSummaryInformation", &[("Author", 14, b"WriterTwo")])],
    );
    let conflict = build_v5_container(
        &[
            StreamSpec::single("SceneGraph", b"sg"),
            StreamSpec::single("CATPropertySets", &props_a),
            StreamSpec::single("CATPropertySets", &props_b),
        ],
        &[],
        0xaa,
        false,
        b"tail",
    );
    let decoded = CgrCodec
        .decode(
            &mut Cursor::new(conflict.as_slice()),
            &DecodeOptions::default(),
        )
        .expect("decode conflict");
    assert_eq!(attr(&decoded, "cgr.author"), None);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::MetadataUnreadable.matches(l)));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|l| CgrLossCode::ContainerNoncanonical.matches(l)));
}

fn preview_losses(preview: &[u8]) -> usize {
    let cgr = build_v5_container(
        &[
            StreamSpec::single("SceneGraph", b"sg"),
            StreamSpec::single("CATPreview", preview),
        ],
        b"",
        0xff,
        true,
        &[],
    );
    CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode")
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "metadata.preview-unreadable")
        .count()
}

#[test]
fn a_damaged_preview_is_reported_and_an_empty_one_is_not() {
    let whole = minimal_jpeg_stream(64, 48, 3);
    assert_eq!(preview_losses(&whole[..whole.len() - 1]), 1);
    assert_eq!(preview_losses(&[0, 0, 0, 0]), 0);
    assert_eq!(preview_losses(&whole), 0);
}

#[test]
fn main_data_scene_tree_decodes_into_meshes_owned_by_a_definition() {
    use cadmpeg_cgr::test_support::{square_span, tree, SQUARE_TRIANGLES};
    use cadmpeg_ir::tessellation::Meshed;

    let mut main = vec![0x62, 0x00];
    main.extend_from_slice(&tree(true, &[square_span([255, 0, 0, 255])])[6..]);
    let bytes = build_v5_container(
        &[
            StreamSpec::single("SceneGraph", b"property-block"),
            StreamSpec::single("MainDataStream", &main),
        ],
        &[],
        0xff,
        true,
        &[],
    );
    assert_eq!(detect_bytes(&bytes), Confidence::High);
    let decoded = decode_bytes(&bytes);
    let ir = decoded.ir();

    let surfaces: Vec<_> = ir
        .model
        .tessellations
        .iter()
        .filter(|mesh| mesh.triangle_count() > 0)
        .collect();
    let [surface] = surfaces.as_slice() else {
        panic!("one surface: {:?}", decoded.report().losses);
    };
    assert_eq!(surface.triangle_count(), SQUARE_TRIANGLES);
    assert_eq!(surface.vertex_normals().len(), 4);
    assert_eq!(
        surface
            .chordal_deflection()
            .map(cadmpeg_ir::scalar::NonNegativeReal::get),
        Some(0.25)
    );
    assert!(matches!(
        &surface.of,
        Meshed::Definition { visible: None, .. }
    ));
    // The edge of the surface's own points is a second, triangle-free mesh.
    assert_eq!(ir.model.tessellations.len(), 2);
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert!(ir.model.product_definitions[0].is_root());
    assert_eq!(ir.model.appearances.len(), 1);
}

#[test]
fn empty_scene_emits_no_product_definition_and_overlapping_cfv2_extent_is_rejected() {
    let empty = simple_cgr(b"opaque-scene-graph");
    let decoded = decode_bytes(&empty);
    assert!(decoded.ir().model.tessellations.is_empty());
    assert!(decoded.ir().model.product_definitions.is_empty());

    let mut bad = build_v5_container(
        &[StreamSpec::single("SceneGraph", b"opaque-scene-graph")],
        &[],
        0xff,
        true,
        &[],
    );
    let dir_off = u32::from_be_bytes(bad[8..12].try_into().expect("dir_off"));
    let dir_slice = &mut bad[usize::try_from(dir_off).expect("usize")..];
    // Locate the sole extent record (phys_off == 64) and point it into the directory.
    let marker = 64_u32.to_be_bytes();
    let pos = dir_slice
        .windows(4)
        .position(|w| w == marker)
        .expect("phys_off 64");
    dir_slice[pos..pos + 4].copy_from_slice(&dir_off.to_be_bytes());
    assert_eq!(detect_bytes(&bad), Confidence::No);
}

#[test]
fn truncated_prefixes_never_panic_and_zero_input_limit_refuses_session() {
    use cadmpeg_core::decode::LimitScope;

    let bytes = simple_cgr(b"opaque-scene-graph");
    for len in [0usize, 1, 8, 16, 64, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        drop(CgrCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default()));
        drop(CgrCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default()));
    }

    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 0;
    let err = CgrCodec
        .decode(
            &mut Cursor::new(bytes.as_slice()),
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
fn unreadable_property_stream_does_not_abort_preview_or_scene_graph() {
    let preview = minimal_jpeg_stream(32, 24, 3);
    let mut bad_props = build_property_sets(
        false,
        &[("CATSummaryInformation", &[("Author", 14, b"Writer")])],
    );
    bad_props.truncate(4);
    let cgr = build_v5_container(
        &[
            StreamSpec::single("SceneGraph", b"sg-bytes"),
            StreamSpec::single("CATPropertySets", &bad_props),
            StreamSpec::single("CATPreview", &preview),
        ],
        &[],
        0xff,
        true,
        &[],
    );
    let decoded = CgrCodec
        .decode(&mut Cursor::new(cgr.as_slice()), &DecodeOptions::default())
        .expect("decode survives damaged property stream");
    assert_eq!(attr(&decoded, "cgr.preview.width"), Some("32"));
    assert_eq!(attr(&decoded, "cgr.preview.height"), Some("24"));
    assert_eq!(attr(&decoded, "cgr.author"), None);
}
