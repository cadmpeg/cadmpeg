// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the classic MFC binary `SketchUp` reader.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{
    parse_header, read_model, scan_structure, ClassicThumbnail, CDIB_MARKER, VERSION_MAP_MARKER,
    VERSION_MAP_TERMINATOR,
};
use crate::container::{parse_preamble, PreambleOutcome};
use crate::loss::SkpLossCode;
use crate::model::{DefinitionKind, DimensionKind, InstanceKind, SkpFamily};
use crate::test_support::{build_classic_skp, minimal_png, push_mfc_utf16, ClassicFixture};
use crate::SkpCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

fn push_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_vec3(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        push_f64(out, c);
    }
}

fn push_new_class(out: &mut Vec<u8>, schema: u16, name: &str) {
    push_u16(out, 0xFFFF);
    push_u16(out, schema);
    let len = u16::try_from(name.len()).expect("class name fits u16");
    push_u16(out, len);
    out.extend_from_slice(name.as_bytes());
}

fn push_class_ref(out: &mut Vec<u8>, class_slot: u16) {
    push_u16(out, 0x8000 | class_slot);
}

fn push_preamble(out: &mut Vec<u8>, has_pid: bool) {
    push_u16(out, 0); // null CAttributeContainer
    if has_pid {
        push_u8(out, 0); // pid bitmask = 0
    }
}

fn push_draw_base_v5(out: &mut Vec<u8>, mat_slot: u16, layer_slot: u16) {
    push_u16(out, mat_slot);
    push_u8(out, 0); // hidden
    push_u8(out, 1); // casts_shadows
    push_u8(out, 1); // receives_shadows
    push_u8(out, 0); // soft
    push_u8(out, 0); // smooth
    push_u8(out, 0); // reserved
    push_u16(out, layer_slot);
}

fn build_synthetic_v20_triangle(trailing: &[u8], truncate_at: Option<usize>) -> Vec<u8> {
    let png = minimal_png();
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{20.1.1}");
    out.extend_from_slice(&[0x11; 16]);
    push_mfc_utf16(&mut out, "synthetic.skp");
    push_u32(&mut out, 1_700_000_000);

    // Slot 1: class CVersionMap, slot 2: obj CVersionMap
    out.extend_from_slice(&VERSION_MAP_MARKER);
    for (cls, ver) in [
        ("CAttributeNamed", 1_u32),
        ("CCamera", 5),
        ("CCustomLineStyle", 3),
        ("CDib", 3),
        ("CDimensionLinear", 6),
        ("CDrawingElement", 9),
        ("CEntity", 5),
        ("CLayer", 3),
        ("CLayerManager", 7),
        ("CRenderingOptions", 39),
        ("CSkFont", 1),
        ("CSketchUpModel", 29),
        ("CSkpStyle", 2),
        ("CTextStyle", 5),
        (VERSION_MAP_TERMINATOR, 0),
    ] {
        push_mfc_utf16(&mut out, cls);
        push_u32(&mut out, ver);
    }

    // Model header + preview CDib (slot 3 class, slot 4 obj)
    push_u32(&mut out, 1); // w1
    push_u32(&mut out, 1200); // codepage
    push_u32(&mut out, 0); // w2 == 0 WITH preview CDib present
    push_u64(&mut out, 500); // next_persistent_id
    out.extend_from_slice(&CDIB_MARKER);
    push_u32(&mut out, 4); // PNG
    push_u32(&mut out, u32::try_from(png.len()).expect("png fits u32"));
    out.extend_from_slice(&png);
    push_u32(&mut out, 1);
    out.extend_from_slice(&[0; 7]);
    push_u32(&mut out, 0);
    push_mfc_utf16(&mut out, "Test model");

    // SUOptionsManager with UnitsOptions = Millimeter (2)
    push_u32(&mut out, 3);
    push_u32(&mut out, 1);
    push_mfc_utf16(&mut out, "UnitsOptions");
    push_mfc_utf16(&mut out, "LengthUnit");
    push_u8(&mut out, 4); // i32
    push_u32(&mut out, 2);
    push_mfc_utf16(&mut out, "");

    // Model attrs (slot 5 class CAttributeContainer, slot 6 obj, slot 7 class CAttributeNamed, slot 8 obj)
    push_new_class(&mut out, 0, "CAttributeContainer");
    push_preamble(&mut out, true);
    push_new_class(&mut out, 1, "CAttributeNamed");
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_mfc_utf16(&mut out, "ModelMeta");
    push_mfc_utf16(&mut out, "Nested");
    push_u8(&mut out, 11); // array
    push_u32(&mut out, 2);
    push_u8(&mut out, 10); // string
    push_mfc_utf16(&mut out, "first");
    push_u8(&mut out, 11); // nested array
    push_u32(&mut out, 1);
    push_u8(&mut out, 4); // i32
    push_u32(&mut out, 42);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0); // v7+ trailing u32
    push_u16(&mut out, 0); // end CAttributeContainer
    push_u16(&mut out, 0); // pre_cam_ref

    // Start camera (slot 9 class CCamera, slot 10 obj)
    push_new_class(&mut out, 5, "CCamera");
    push_vec3(&mut out, [0.0, -10.0, 10.0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 100.0);
    push_u8(&mut out, 1);
    push_f64(&mut out, 35.0);
    push_f64(&mut out, 10.0);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_f64(&mut out, 1.0);
    push_u8(&mut out, 1);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_f64(&mut out, 0.0);
    push_u8(&mut out, 0);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);

    // CRenderingOptions@39 (213 bytes) + post_ro (8 bytes)
    push_preamble(&mut out, true);
    let mut ro = vec![0_u8; 213];
    ro[0] = 2; // render_mode
    out.extend_from_slice(&ro);
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    // CComponent base (root CDrawingElement incl. null layer)
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);

    // CMaterialManager (1 solid material: slot 11 class CMaterial, slot 12 obj)
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 12, "CMaterial");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Brick");
    push_u16(&mut out, 0);
    out.extend_from_slice(&[200, 80, 60, 255]);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_f64(&mut out, 0.3);
    push_u8(&mut out, 1);
    push_u16(&mut out, 0); // active_material

    // CLayerManager (1 layer: slot 13 class CLayer, slot 14 obj)
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 3, "CLayer");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Layer0");
    out.extend_from_slice(&[0, 0, 0, 0]);
    push_mfc_utf16(&mut out, "Layer_Layer0");
    push_u16(&mut out, 0x0100);
    out.extend_from_slice(&[255, 255, 255, 255]);
    push_mfc_utf16(&mut out, "");
    out.extend_from_slice(&[0; 21]);
    push_u16(&mut out, 0); // v19+ null line style
    push_u16(&mut out, 14); // active_layer = slot 14

    // CDefinitionList (v20 CLayerManager@7 root CLayerGroup body)
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0); // subfolder_count = 0
    push_u32(&mut out, 0); // layer_count = 0
    push_u8(&mut out, 1); // visible
    push_u32(&mut out, 0); // def_count = 0

    // RootEntities: 1 face with 3 vertices, 3 edges, 1 loop (slot 15+)
    push_u32(&mut out, 1);
    push_new_class(&mut out, 3, "CFace"); // class 15, obj 16
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 12, 14); // mat=Brick(12), layer=Layer0(14)
    for c in [0.0, 0.0, 1.0, 0.0] {
        push_f64(&mut out, c);
    }
    push_u32(&mut out, 1); // 1 loop
    push_new_class(&mut out, 1, "CLoop"); // class 17, obj 18
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 0]); // outer
                                    // EdgeUse 0 -> Edge 0 -> V0(0,0,0), V1(10,0,0)
    push_new_class(&mut out, 1, "CEdgeUse"); // class 19, obj 20
    push_preamble(&mut out, true);
    push_new_class(&mut out, 2, "CEdge"); // class 21, obj 22
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 14);
    push_new_class(&mut out, 0, "CVertex"); // class 23, obj 24
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_class_ref(&mut out, 23); // obj 25 = V1
    push_preamble(&mut out, true);
    push_vec3(&mut out, [10.0, 0.0, 0.0]);
    push_u16(&mut out, 0); // curve = null
    push_u8(&mut out, 0); // sense = forward
    push_u16(&mut out, 18); // parent = loop 18
                            // EdgeUse 1 -> Edge 1 -> V1(25), V2(obj 28)
    push_class_ref(&mut out, 19); // obj 26
    push_preamble(&mut out, true);
    push_class_ref(&mut out, 21); // obj 27
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 14);
    push_u16(&mut out, 25);
    push_class_ref(&mut out, 23); // obj 28 = V2
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 10.0, 0.0]);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, 18);
    // EdgeUse 2 -> Edge 2 -> V2(28), V0(24)
    push_class_ref(&mut out, 19); // obj 29
    push_preamble(&mut out, true);
    push_class_ref(&mut out, 21); // obj 30
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 14);
    push_u16(&mut out, 28);
    push_u16(&mut out, 24);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, 18);
    push_u16(&mut out, 0); // end CLoop uses
    push_u16(&mut out, 0); // CFace back_material = null

    // Root rels
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    // CShadowInfo
    push_preamble(&mut out, true);
    push_u32(&mut out, 1_600_000_000);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "TestCity");
    push_mfc_utf16(&mut out, "US");
    push_f64(&mut out, -105.0);
    push_f64(&mut out, 40.0);
    push_f64(&mut out, -7.0);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    out.extend_from_slice(&[0, 1, 1, 0]);
    push_u32(&mut out, 80);
    push_u32(&mut out, 45);
    push_u8(&mut out, 0);

    // CPageList
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    // CSketchCS + post_axes
    push_preamble(&mut out, true);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [1.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    out.extend_from_slice(&[0; 68]);

    // CDimensionStyle (slot 31 class CSkFont, slot 32 obj)
    push_preamble(&mut out, true);
    push_new_class(&mut out, 1, "CSkFont");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Arial");
    push_u16(&mut out, 0);
    push_u32(&mut out, 12);
    push_u8(&mut out, 0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 58]);

    // CTextStyle
    push_preamble(&mut out, true);
    push_u16(&mut out, 32);
    out.extend_from_slice(&[0; 22]);
    push_u16(&mut out, 32);

    // CFontManager + CLineStyleManager (v19+)
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    // CSkpStyleManager (v6+)
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);

    // CWatermarkManager (v7+)
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 1);

    // Schemas (v14+) + optional v18+ EOF u32
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    out.extend_from_slice(trailing);
    if let Some(len) = truncate_at {
        out.truncate(len);
    }
    out
}

#[test]
fn parses_classic_header_version_map_and_v20_thumbnail() {
    let png = minimal_png();
    let bytes = build_classic_skp(&ClassicFixture {
        version: "20.2.160",
        saved_path: "model.skp",
        timestamp: 1_600_000_000,
        class_entries: &[("CArcCurve", 3), ("CFace", 4)],
        include_terminator: true,
        include_v18_prefix: true,
        thumbnail_format: Some(4),
        thumbnail_bytes: Some(&png),
        trailing_bytes: &[1, 2, 3, 4],
    });
    let root = View::over_retained(&bytes);
    let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
        panic!("preamble should parse");
    };
    let after = root.child(preamble.body_offset, root.end()).unwrap();
    let header = parse_header(after).expect("classic header parses");
    assert_eq!(header.saved_path, "model.skp");
    assert_eq!(header.saved_timestamp, 1_600_000_000);

    let scanned = scan_structure(root, &header);
    assert_eq!(scanned.version_map.entry_count, 2);
    assert!(scanned.version_map.terminated);
    assert!(!scanned.version_map.capped);
    let ClassicThumbnail::Png(extracted) = scanned.thumbnail else {
        panic!("expected PNG thumbnail");
    };
    assert_eq!(extracted.window(), png.as_slice());
    assert_eq!(bytes.len() - scanned.model_offset, 4);
}

#[test]
fn reads_complete_v20_classic_model_to_exact_eof() {
    let bytes = build_synthetic_v20_triangle(&[], None);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
        panic!("preamble");
    };
    let header = parse_header(root.child(preamble.body_offset, root.end()).unwrap()).unwrap();
    let mut losses = Vec::new();
    let model = read_model(&ctx, root, &header, &preamble.version, true, &mut losses).unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(model.metadata.family, SkpFamily::Classic);
    assert_eq!(model.metadata.units_name.as_deref(), Some("Millimeter"));
    assert_eq!(model.metadata.preview_thumbnail_png, Some(minimal_png()));
    assert_eq!(model.materials.len(), 1);
    assert_eq!(model.materials[0].name, "Brick");
    assert_eq!(model.layers.len(), 1);
    assert_eq!(model.layers[0].name, "Layer0");
    let root_def = model.root().unwrap();
    assert_eq!(root_def.kind, DefinitionKind::Root);
    assert_eq!(root_def.vertices.len(), 3);
    assert_eq!(root_def.edges.len(), 3);
    assert_eq!(root_def.faces.len(), 1);
    assert_eq!(model.dicts(model.model_attr_dicts).len(), 1);
    assert_eq!(model.fonts.len(), 1);
    assert_eq!(model.fonts[0].face_name, "Arial");
    assert_eq!(model.dicts(model.model_attr_dicts)[0].name, "ModelMeta");
    let entries = model.dict_entries(&model.dicts(model.model_attr_dicts)[0]);
    assert_eq!(entries.len(), 1);
    let crate::model::AttrValue::Array(span) = entries[0].value else {
        panic!("expected outer array");
    };
    let outer = model.attr_array(span);
    assert_eq!(outer.len(), 2);
    assert!(matches!(&outer[0], crate::model::AttrValue::String(s) if s == "first"));
    let crate::model::AttrValue::Array(inner_span) = outer[1] else {
        panic!("expected inner array");
    };
    assert_eq!(
        model.attr_array(inner_span),
        &[crate::model::AttrValue::Int32(42)]
    );
    let _ = (DimensionKind::Linear, InstanceKind::Component);
}

#[test]
fn reads_nested_attribute_arrays_iteratively_past_default_recursion() {
    use super::archive::Archive;
    let depth = 120_usize;
    let mut bytes = Vec::new();
    for _ in 0..depth {
        push_u8(&mut bytes, 11);
        push_u32(&mut bytes, 1);
    }
    push_u8(&mut bytes, 4);
    push_u32(&mut bytes, 99);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ar = Archive::new(&ctx, root, true, 20);
    let first = ar.u8().unwrap();
    let value = ar.read_typed_value(first).unwrap();
    let mut cur = &value;
    let mut levels = 0_usize;
    while let super::objects::RawAttrValue::Array(items) = cur {
        assert_eq!(items.len(), 1);
        levels += 1;
        cur = &items[0];
    }
    assert_eq!(levels, depth);
    assert!(matches!(cur, super::objects::RawAttrValue::Int32(99)));
}

#[test]
fn reads_ansi_single_byte_cstring_mode() {
    use super::archive::Archive;
    let mut bytes = Vec::new();
    push_u8(&mut bytes, 5);
    bytes.extend_from_slice(b"Hello");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ar = Archive::new(&ctx, root, false, 5);
    assert_eq!(ar.cstring().unwrap(), "Hello");
}

#[test]
fn preserves_partial_model_and_reports_one_loss_on_trailing_bytes() {
    let bytes = build_synthetic_v20_triangle(&[0xDE, 0xAD], None);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
        panic!("preamble");
    };
    let header = parse_header(root.child(preamble.body_offset, root.end()).unwrap()).unwrap();
    let mut losses = Vec::new();
    let model = read_model(&ctx, root, &header, &preamble.version, true, &mut losses).unwrap();
    assert_eq!(losses.len(), 1);
    assert!(SkpLossCode::ModelStreamUnreadable.matches(&losses[0]));
    assert!(losses[0].message.contains("2 unexpected trailing bytes"));
    assert_eq!(model.root().unwrap().faces.len(), 1);
}

#[test]
fn preserves_earlier_sections_when_truncated_mid_stream() {
    let full = build_synthetic_v20_triangle(&[], None);
    let bytes = build_synthetic_v20_triangle(&[], Some(full.len() - 40));
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
        panic!("preamble");
    };
    let header = parse_header(root.child(preamble.body_offset, root.end()).unwrap()).unwrap();
    let mut losses = Vec::new();
    let model = read_model(&ctx, root, &header, &preamble.version, true, &mut losses).unwrap();
    assert_eq!(losses.len(), 1);
    assert!(SkpLossCode::ModelStreamUnreadable.matches(&losses[0]));
    assert_eq!(model.materials.len(), 1);
    assert_eq!(model.layers.len(), 1);
    assert_eq!(model.root().unwrap().faces.len(), 1);
}

fn decode_classic_fixture(
    bytes: &[u8],
) -> (
    crate::model::SkpModel,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let mut cursor = Cursor::new(bytes);
    let _decoded = SkpCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("public decode succeeds");
    let PreambleOutcome::Ok(preamble) = parse_preamble(root) else {
        panic!("preamble");
    };
    let header = parse_header(root.child(preamble.body_offset, root.end()).unwrap()).unwrap();
    let mut losses = Vec::new();
    let model = read_model(&ctx, root, &header, &preamble.version, true, &mut losses).unwrap();
    (model, losses)
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "test fixture toggles for optional synthetic classic sections"
)]
#[derive(Default)]
struct CustomV20Opts {
    major: u32,
    extra_mats: Vec<(String, [u8; 4], f64, bool)>,
    extra_root_entities: Vec<u8>,
    extra_root_count: u32,
    ftc_on_face: bool,
    with_ellipse_arc: bool,
    with_dim_and_text: bool,
    with_radial_dim: bool,
    v4_draw_flags: bool,
}

fn push_draw_base_v4(
    out: &mut Vec<u8>,
    mat_slot: u16,
    hidden: u8,
    soft: u8,
    smooth: u8,
    layer_slot: u16,
) {
    push_u16(out, mat_slot);
    push_u8(out, hidden);
    push_u8(out, 1);
    push_u8(out, 1);
    push_u8(out, soft);
    push_u8(out, smooth);
    push_u16(out, layer_slot);
}

fn build_custom_classic(opts: &CustomV20Opts) -> Vec<u8> {
    let major = if opts.major == 0 { 20 } else { opts.major };
    let has_pid = major >= 17;
    let has_preamble = major >= 4;
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, &format!("{{{major}.0.1}}"));
    out.extend_from_slice(&[0x22; 16]);
    push_mfc_utf16(&mut out, "fixture.skp");
    push_u32(&mut out, 1_700_000_000);

    out.extend_from_slice(&VERSION_MAP_MARKER);
    let ro_ver = if major >= 17 { 39_u32 } else { 22 };
    let c_entity_ver = if has_pid { 5_u32 } else { 3 };
    let c_lm_ver = if major >= 20 { 7_u32 } else { 3 };
    let c_dim_ver = if major >= 6 { 6_u32 } else { 4 };
    let c_attr_named_ver = u32::from(major >= 7);
    let c_layer_ver = if major >= 19 { 3_u32 } else { 2 };
    let c_cam_ver = if major >= 6 { 5_u32 } else { 4 };
    for (cls, ver) in [
        ("CAttributeNamed", c_attr_named_ver),
        ("CCamera", c_cam_ver),
        ("CDib", 3),
        ("CDimensionLinear", c_dim_ver),
        ("CDimensionRadial", 2),
        ("CDrawingElement", if major >= 17 { 9 } else { 3 }),
        ("CEntity", c_entity_ver),
        ("CLayer", c_layer_ver),
        ("CLayerManager", c_lm_ver),
        ("CRenderingOptions", ro_ver),
        ("CSkFont", u32::from(major >= 6)),
        ("CSketchUpModel", if major >= 17 { 29 } else { 10 }),
        ("CSkpStyle", 2),
        ("CTextStyle", if major >= 6 { 5 } else { 2 }),
        (VERSION_MAP_TERMINATOR, 0),
    ] {
        push_mfc_utf16(&mut out, cls);
        push_u32(&mut out, ver);
    }

    push_u32(&mut out, 1);
    push_u32(&mut out, 1200);
    if major >= 6 {
        push_u32(&mut out, 0);
    }
    if has_pid {
        push_u64(&mut out, 500);
    }
    push_u16(&mut out, 0);
    push_u32(&mut out, 1);
    let pad = if major >= 17 {
        7
    } else if major >= 4 {
        6
    } else {
        3
    };
    out.extend(std::iter::repeat_n(0_u8, pad));
    if major >= 7 {
        push_u32(&mut out, 0);
    }
    push_mfc_utf16(&mut out, "Custom fixture");

    if major >= 7 {
        push_u32(&mut out, 3);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
    }

    // Start camera (slot 3 class, slot 4 obj)
    push_new_class(&mut out, u16::try_from(c_cam_ver).unwrap(), "CCamera");
    push_vec3(&mut out, [0.0, -10.0, 10.0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 100.0);
    push_u8(&mut out, 1);
    push_f64(&mut out, 35.0);
    push_f64(&mut out, 10.0);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_f64(&mut out, 1.0);
    push_u8(&mut out, 1);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    if major >= 6 {
        push_f64(&mut out, 0.0);
        push_u8(&mut out, 0);
        push_f64(&mut out, 1.0);
        push_f64(&mut out, 0.0);
        push_f64(&mut out, 0.0);
    } else {
        out.extend_from_slice(&[0; 8]);
    }

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    let ro_len = if ro_ver == 39 { 213 } else { 125 };
    out.extend(std::iter::repeat_n(0_u8, ro_len));
    out.extend(std::iter::repeat_n(0_u8, if major >= 6 { 8 } else { 4 }));

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    if major < 5 {
        push_draw_base_v4(&mut out, 0, 0, 0, 0, 0);
    } else {
        push_draw_base_v5(&mut out, 0, 0);
    }

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    let mat_list = if opts.extra_mats.is_empty() {
        vec![("Opaque".to_owned(), [100, 120, 140, 255], 0.0, false)]
    } else {
        opts.extra_mats.clone()
    };
    push_u32(&mut out, u32::try_from(mat_list.len()).unwrap());
    let mut next_slot = 5_u16;
    let mut mat_class = 0_u16;
    for (mi, (name, rgba, trans, use_trans)) in mat_list.iter().enumerate() {
        if mi == 0 {
            push_new_class(&mut out, 12, "CMaterial");
            mat_class = next_slot;
            next_slot += 1;
        } else {
            push_class_ref(&mut out, mat_class);
        }
        next_slot += 1;
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        push_mfc_utf16(&mut out, name);
        push_u16(&mut out, 0);
        out.extend_from_slice(rgba);
        push_mfc_utf16(&mut out, "");
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_f64(&mut out, *trans);
        push_u8(&mut out, u8::from(*use_trans));
    }
    push_u16(&mut out, 0);

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 1);
    push_new_class(&mut out, u16::try_from(c_layer_ver).unwrap(), "CLayer");
    next_slot += 1;
    let layer_slot = next_slot;
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_mfc_utf16(&mut out, "Layer0");
    out.extend_from_slice(&[0, 0, 0, 0]);
    push_mfc_utf16(&mut out, "Layer_Layer0");
    push_u16(&mut out, 0x0100);
    out.extend_from_slice(&[255, 255, 255, 255]);
    push_mfc_utf16(&mut out, "");
    out.extend(std::iter::repeat_n(0_u8, if major < 4 { 17 } else { 21 }));
    if major >= 19 {
        push_u16(&mut out, 0);
    }
    push_u16(&mut out, layer_slot);

    if c_lm_ver >= 7 {
        push_preamble(&mut out, has_pid);
        push_mfc_utf16(&mut out, "");
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u8(&mut out, 0);
    }
    push_u32(&mut out, 0);

    let mut root_count = 1_u32 + opts.extra_root_count;
    if opts.with_dim_and_text {
        root_count += 2;
    }
    if opts.with_radial_dim {
        root_count += 1;
    }
    push_u32(&mut out, root_count);

    next_slot += 1;
    let face_obj = next_slot;
    next_slot += 1;
    push_new_class(&mut out, 3, "CFace");
    if has_preamble {
        if opts.ftc_on_face {
            push_new_class(&mut out, 0, "CAttributeContainer");
            next_slot += 2;
            push_preamble(&mut out, has_pid);
            push_new_class(&mut out, 4, "CFaceTextureCoords");
            next_slot += 2;
            push_preamble(&mut out, has_pid);
            push_u32(&mut out, 0);
            for v in [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 0.0, 0.0, 1.0] {
                push_f64(&mut out, v);
            }
            for v in [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0] {
                push_f64(&mut out, v);
            }
            let pins = [
                [0.0, 0.0, -19.685, 0.0],
                [-120.0, 0.0, -39.37, 19.685],
                [0.0, 48.0, 0.0, 19.685],
                [-120.0, 48.0, -19.685, 39.37],
            ];
            push_u32(&mut out, 4);
            for p in pins {
                for c in p {
                    push_f64(&mut out, c);
                }
            }
            push_u32(&mut out, 0);
            push_u32(&mut out, 3);
            push_u32(&mut out, 2);
            push_u16(&mut out, 0);
            if has_pid {
                push_u8(&mut out, 0);
            }
        } else {
            push_preamble(&mut out, has_pid);
        }
    }
    if opts.v4_draw_flags {
        push_draw_base_v4(&mut out, 0, 1, 0, 0, layer_slot);
    } else if major < 5 {
        push_draw_base_v4(&mut out, 0, 0, 0, 0, layer_slot);
    } else {
        push_draw_base_v5(&mut out, 0, layer_slot);
    }
    for c in [0.0, 0.0, 1.0, 0.0] {
        push_f64(&mut out, c);
    }
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CLoop");
    next_slot += 1;
    let loop_obj = next_slot;
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    out.extend_from_slice(&[1, 0]);

    push_new_class(&mut out, 1, "CEdgeUse");
    let eu_cls = next_slot;
    next_slot += 2;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_new_class(&mut out, 2, "CEdge");
    let e_cls = next_slot;
    next_slot += 2;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    if opts.v4_draw_flags {
        push_draw_base_v4(&mut out, 0, 0, 1, 1, layer_slot);
    } else if major < 5 {
        push_draw_base_v4(&mut out, 0, 0, 0, 0, layer_slot);
    } else {
        push_draw_base_v5(&mut out, 0, layer_slot);
    }
    push_new_class(&mut out, 0, "CVertex");
    let v_cls = next_slot;
    next_slot += 1;
    let v0_obj = next_slot;
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_class_ref(&mut out, v_cls);
    let v1_obj = next_slot;
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_vec3(&mut out, [10.0, 0.0, 0.0]);
    let mut arc_curve_obj = 0_u16;
    if opts.with_ellipse_arc {
        push_new_class(&mut out, 1, "CArcCurve");
        next_slot += 1;
        arc_curve_obj = next_slot;
        next_slot += 1;
        push_preamble(&mut out, has_pid);
        push_u8(&mut out, 0);
        push_u32(&mut out, 24);
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
        push_vec3(&mut out, [-1.0, 0.0, 0.0]);
        push_vec3(&mut out, [0.0, -6.266_601_562_5, 0.0]);
        push_f64(&mut out, 0.0);
        push_f64(&mut out, std::f64::consts::PI);
        push_vec3(&mut out, [0.0, 0.0, 5.558_203_125]);
    } else {
        push_u16(&mut out, 0);
    }
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);

    push_class_ref(&mut out, eu_cls);
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_class_ref(&mut out, e_cls);
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    if opts.v4_draw_flags {
        push_draw_base_v4(&mut out, 0, 1, 0, 0, layer_slot);
    } else if major < 5 {
        push_draw_base_v4(&mut out, 0, 0, 0, 0, layer_slot);
    } else {
        push_draw_base_v5(&mut out, 0, layer_slot);
    }
    push_u16(&mut out, v1_obj);
    push_class_ref(&mut out, v_cls);
    let v2_obj = next_slot;
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_vec3(&mut out, [0.0, 10.0, 0.0]);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);

    push_class_ref(&mut out, eu_cls);
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_class_ref(&mut out, e_cls);
    next_slot += 1;
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    if major < 5 {
        push_draw_base_v4(&mut out, 0, 0, 0, 0, layer_slot);
    } else {
        push_draw_base_v5(&mut out, 0, layer_slot);
    }
    push_u16(&mut out, v2_obj);
    push_u16(&mut out, v0_obj);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);

    let mut font_obj = 0_u16;
    if opts.with_dim_and_text {
        push_new_class(&mut out, 6, "CDimensionLinear");
        next_slot += 2;
        push_preamble(&mut out, has_pid);
        push_draw_base_v5(&mut out, 0, layer_slot);
        push_mfc_utf16(&mut out, "10in");
        push_new_class(&mut out, 1, "CSkFont");
        next_slot += 1;
        font_obj = next_slot;
        next_slot += 1;
        push_preamble(&mut out, has_pid);
        push_mfc_utf16(&mut out, "Arial");
        push_u16(&mut out, 0);
        push_u32(&mut out, 12);
        push_u8(&mut out, 0);
        push_f64(&mut out, 10.0);
        out.extend_from_slice(&[0; 5]);
        push_u32(&mut out, 2);
        push_u32(&mut out, 4);
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
        push_u16(&mut out, v0_obj);
        push_u16(&mut out, 0);
        push_u32(&mut out, 1);
        push_u16(&mut out, face_obj);
        push_u32(&mut out, 0);
        push_u32(&mut out, 2);
        push_u32(&mut out, 4);
        push_vec3(&mut out, [10.0, 0.0, 0.0]);
        push_u16(&mut out, 0x7FFF);
        push_u32(&mut out, u32::from(v1_obj));
        push_u16(&mut out, 0);
        push_u32(&mut out, 1);
        push_u16(&mut out, 0x7FFF);
        push_u32(&mut out, u32::from(face_obj));
        push_u32(&mut out, 0);
        let mut plane_tail = [0_u8; 72];
        plane_tail[16..24].copy_from_slice(&1.0_f64.to_le_bytes());
        plane_tail[24..32].copy_from_slice(&1.0_f64.to_le_bytes());
        plane_tail[48..52].copy_from_slice(&1_u32.to_le_bytes());
        plane_tail[52..60].copy_from_slice(&2.5_f64.to_le_bytes());
        out.extend_from_slice(&plane_tail);

        push_new_class(&mut out, 1, "CText");
        next_slot += 2;
        push_preamble(&mut out, has_pid);
        push_draw_base_v5(&mut out, 0, layer_slot);
        push_u16(&mut out, font_obj);
        push_f64(&mut out, 0.1);
        push_f64(&mut out, 0.2);
        push_u32(&mut out, 2);
        push_u32(&mut out, 4);
        push_vec3(&mut out, [1.0, 1.0, 0.0]);
        push_u16(&mut out, face_obj);
        push_u16(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        let mut ttail = [0_u8; 63];
        ttail[48..52].copy_from_slice(&2_u32.to_le_bytes());
        ttail[62] = 1;
        out.extend_from_slice(&ttail);
        push_mfc_utf16(&mut out, "Label");
        out.extend_from_slice(&[0; 5]);
    }

    if opts.with_radial_dim {
        push_new_class(&mut out, 2, "CDimensionRadial");
        next_slot += 2;
        push_preamble(&mut out, has_pid);
        push_draw_base_v5(&mut out, 0, layer_slot);
        push_mfc_utf16(&mut out, "");
        if font_obj == 0 {
            push_new_class(&mut out, 1, "CSkFont");
            next_slot += 1;
            font_obj = next_slot;
            next_slot += 1;
            push_preamble(&mut out, has_pid);
            push_mfc_utf16(&mut out, "Arial");
            push_u16(&mut out, 0);
            push_u32(&mut out, 12);
            push_u8(&mut out, 0);
            push_f64(&mut out, 10.0);
        } else {
            push_u16(&mut out, font_obj);
        }
        out.extend_from_slice(&[0; 5]);
        push_u16(&mut out, arc_curve_obj);
        push_f64(&mut out, 4.371_072_930_415_077);
        push_f64(&mut out, -79.210_601_882_608_37);
        push_u8(&mut out, 1);
    }

    out.extend_from_slice(&opts.extra_root_entities);

    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 1_600_000_000);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    out.extend_from_slice(&[0, 1, 1, 0]);
    push_u32(&mut out, 80);
    push_u32(&mut out, 45);
    push_u8(&mut out, 0);

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    if has_preamble {
        push_preamble(&mut out, has_pid);
        if major < 17 {
            push_u8(&mut out, 0);
        }
        push_preamble(&mut out, has_pid);
    } else {
        out.extend_from_slice(&[0; 3]);
    }
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [1.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    let post_axes_len = if major >= 7 {
        68
    } else if major >= 5 {
        64
    } else if major >= 4 {
        63
    } else {
        61
    };
    out.extend(std::iter::repeat_n(0_u8, post_axes_len));

    if major < 7 {
        push_u32(&mut out, 3);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
    }

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    if font_obj == 0 {
        push_new_class(&mut out, u16::from(major >= 6), "CSkFont");
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        push_mfc_utf16(&mut out, "Arial");
        if major >= 6 {
            push_u16(&mut out, 0);
            push_u32(&mut out, 12);
            push_u8(&mut out, 0);
            push_f64(&mut out, 10.0);
        } else {
            out.extend_from_slice(&[0; 6]);
        }
        font_obj = next_slot + 1;
    } else {
        push_u16(&mut out, font_obj);
    }
    out.extend_from_slice(&[0; 58]);

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u16(&mut out, font_obj);
    out.extend(std::iter::repeat_n(0_u8, if major >= 6 { 22 } else { 18 }));
    if major >= 6 {
        push_u16(&mut out, font_obj);
    }

    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 0);
    if major >= 19 {
        push_preamble(&mut out, has_pid);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
    } else if major >= 6 {
        push_u16(&mut out, 0);
    }

    if major >= 6 {
        push_preamble(&mut out, has_pid);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
        push_u8(&mut out, 0);
    }
    if major >= 7 {
        push_preamble(&mut out, has_pid);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u8(&mut out, 1);
    } else if major == 6 {
        out.extend_from_slice(&[0; 6]);
    }
    if major >= 14 {
        push_u32(&mut out, 0);
    }
    if major >= 18 {
        push_u32(&mut out, 1);
    }
    out
}

#[test]
fn decode_keeps_and_validates_dim_and_text_refs() {
    let bytes = build_custom_classic(&CustomV20Opts {
        with_dim_and_text: true,
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let root = model.root().unwrap();
    assert_eq!(root.dimensions.len(), 1);
    let dim = &root.dimensions[0];
    assert!(dim.start.target_entity_id.is_some());
    assert!(dim.end.as_ref().and_then(|e| e.target_entity_id).is_some());
    assert_eq!(dim.start.instance_path.len(), 1);
    assert_eq!(dim.end.as_ref().unwrap().instance_path.len(), 1);
    assert!(matches!(
        dim.start.target_entity_id.and_then(|id| model.entity(id)),
        Some(crate::model::EntityRef::Vertex(_, _))
    ));
    assert!(matches!(
        dim.end
            .as_ref()
            .and_then(|e| e.target_entity_id)
            .and_then(|id| model.entity(id)),
        Some(crate::model::EntityRef::Vertex(_, _))
    ));
    assert_eq!(root.texts.len(), 1);
    let txt = &root.texts[0];
    assert_eq!(txt.body, "Label");
    assert!(matches!(
        txt.attached_entity_id.and_then(|id| model.entity(id)),
        Some(crate::model::EntityRef::Face(_, _))
    ));
}

#[test]
fn material_opacity_and_color_alpha_invert_transparency() {
    let bytes = build_custom_classic(&CustomV20Opts {
        extra_mats: vec![
            ("Glass".to_owned(), [7, 201, 240, 255], 0.52, true),
            ("Metal".to_owned(), [153, 157, 160, 0], 0.5, false),
        ],
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(model.materials.len(), 2);
    let glass = &model.materials[0];
    assert!(glass.use_alpha);
    assert!((glass.alpha.unwrap() - 0.48).abs() < 1e-12);
    assert_eq!(glass.color.unwrap().a, 122);
    let metal = &model.materials[1];
    assert!(!metal.use_alpha);
    assert_eq!(metal.alpha, Some(1.0));
    assert_eq!(metal.color.unwrap().a, 255);
}

#[test]
fn face_texture_coords_swaps_pins_and_keeps_plane_vec() {
    let bytes = build_custom_classic(&CustomV20Opts {
        ftc_on_face: true,
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let root = model.root().unwrap();
    let face = &root.faces[0];
    let fuv = &root.uv_mappings[face.front_uv.unwrap().index()];
    assert_eq!(fuv.samples.len(), 4);
    assert_eq!(fuv.samples[0], ([-19.685, 0.0, 0.0], [0.0, 0.0, 1.0]));
    assert_eq!(fuv.samples[1], ([-39.37, 19.685, 0.0], [-120.0, 0.0, 1.0]));
    assert_eq!(fuv.plane_vec, Some([0.0, 0.0, 1.0]));
    assert_eq!(
        fuv.matrix,
        Some([1.0, 2.0, 3.0, 0.0, 4.0, 5.0, 6.0, 0.0, 7.0, 8.0, 9.0, 0.0, 0.0, 0.0, 0.0, 1.0,])
    );
    let buv = &root.uv_mappings[face.back_uv.unwrap().index()];
    assert!(buv.matrix.is_none());
    assert_eq!(buv.plane_vec, Some([0.0, -1.0, 0.0]));
}

#[test]
fn radial_dimension_stores_angle_and_offset() {
    let bytes = build_custom_classic(&CustomV20Opts {
        with_ellipse_arc: true,
        with_radial_dim: true,
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let root = model.root().unwrap();
    assert_eq!(root.dimensions.len(), 1);
    let dim = &root.dimensions[0];
    assert_eq!(dim.kind, DimensionKind::Diameter);
    assert_eq!(dim.start.point, [0.0, 0.0, 0.0]);
    assert_eq!(dim.offset, Some(-79.210_601_882_608_37));
    assert_eq!(dim.radial_angle, Some(4.371_072_930_415_077));
    assert!(matches!(
        dim.start.target_entity_id.and_then(|id| model.entity(id)),
        Some(crate::model::EntityRef::Curve(_, _))
    ));
}

#[test]
fn v4_draw_base_preserves_hidden_soft_smooth_flags() {
    let bytes = build_custom_classic(&CustomV20Opts {
        major: 4,
        v4_draw_flags: true,
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let root = model.root().unwrap();
    assert!(root.faces[0].flags.is_hidden());
    assert!(root.edges[0].flags.is_soft());
    assert!(root.edges[0].flags.is_smooth());
    assert!(!root.edges[0].flags.is_hidden());
    assert!(root.edges[1].flags.is_hidden());
}

#[test]
fn elliptical_arc_curve_normalizes_axes_and_sets_minor_radius() {
    let bytes = build_custom_classic(&CustomV20Opts {
        with_ellipse_arc: true,
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let root = model.root().unwrap();
    assert_eq!(root.curves.len(), 1);
    let arc = root.curves[0].arc.expect("arc params");
    assert!((arc.radius - 6.266_601_562_5).abs() < 1e-12);
    assert!((arc.minor_radius.unwrap() - 5.558_203_125).abs() < 1e-12);
    let xlen = (arc.x_axis[0].powi(2) + arc.x_axis[1].powi(2) + arc.x_axis[2].powi(2)).sqrt();
    let ylen = (arc.y_axis[0].powi(2) + arc.y_axis[1].powi(2) + arc.y_axis[2].powi(2)).sqrt();
    assert!((xlen - 1.0).abs() < 1e-12);
    assert!((ylen - 1.0).abs() < 1e-12);
}

#[test]
fn closed_curve_chain_walk_handles_out_of_order_edges() {
    // Use a minimal v20 root with 4 vertices & 4 scrambled edges sharing one CCurve.
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{20.0.1}");
    out.extend_from_slice(&[0x33; 16]);
    push_mfc_utf16(&mut out, "chain.skp");
    push_u32(&mut out, 1_700_000_000);
    out.extend_from_slice(&VERSION_MAP_MARKER);
    for (cls, ver) in [
        ("CAttributeNamed", 1_u32),
        ("CCamera", 5),
        ("CDib", 3),
        ("CDrawingElement", 9),
        ("CEntity", 5),
        ("CLayer", 3),
        ("CLayerManager", 7),
        ("CRenderingOptions", 39),
        ("CSkFont", 1),
        ("CSketchUpModel", 29),
        ("CSkpStyle", 2),
        ("CTextStyle", 5),
        (VERSION_MAP_TERMINATOR, 0),
    ] {
        push_mfc_utf16(&mut out, cls);
        push_u32(&mut out, ver);
    }
    push_u32(&mut out, 1);
    push_u32(&mut out, 1200);
    push_u32(&mut out, 0);
    push_u64(&mut out, 500);
    push_u16(&mut out, 0);
    push_u32(&mut out, 1);
    out.extend_from_slice(&[0; 7]);
    push_u32(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 3);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    // CCamera class 3 obj 4
    push_new_class(&mut out, 5, "CCamera");
    push_vec3(&mut out, [0.0, -10.0, 10.0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 100.0);
    push_u8(&mut out, 1);
    push_f64(&mut out, 35.0);
    push_f64(&mut out, 10.0);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_f64(&mut out, 1.0);
    push_u8(&mut out, 1);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_f64(&mut out, 0.0);
    push_u8(&mut out, 0);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    // RO + post_ro + CComponent
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0; 213 + 8]);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    // CMaterialManager
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CLayerManager: class 5 obj 6
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 3, "CLayer");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Layer0");
    out.extend_from_slice(&[0; 4]);
    push_mfc_utf16(&mut out, "Layer_Layer0");
    push_u16(&mut out, 0x0100);
    out.extend_from_slice(&[255; 4]);
    push_mfc_utf16(&mut out, "");
    out.extend_from_slice(&[0; 21]);
    push_u16(&mut out, 0);
    push_u16(&mut out, 6);
    // CDefinitionList root CLayerGroup (inline, no slot): Folder A (visible=true -> 0) > Sub B (visible=false -> 1)
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CLayerGroup"); // class 7, obj 8 (Folder A)
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Folder A");
    push_u32(&mut out, 1);
    push_class_ref(&mut out, 7); // obj 9 (Sub B)
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Sub B");
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);
    push_u16(&mut out, 6); // Layer0 inside Sub B
    push_u8(&mut out, 1); // hidden
    push_u32(&mut out, 0);
    push_u8(&mut out, 0); // visible
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_u32(&mut out, 0); // def_count = 0

    // Root entities: 4 scrambled edges forming closed square 0-1-2-3-0 + 1 section plane
    push_u32(&mut out, 5);
    // E0: V0-V1 (edge class 10 obj 11, v cls 12 v0 13 v1 14, curve cls 15 obj 16)
    push_new_class(&mut out, 2, "CEdge");
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 6);
    push_new_class(&mut out, 0, "CVertex");
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_class_ref(&mut out, 12);
    push_preamble(&mut out, true);
    push_vec3(&mut out, [10.0, 0.0, 0.0]);
    push_new_class(&mut out, 1, "CCurve");
    push_preamble(&mut out, true);
    push_u8(&mut out, 0);
    push_u32(&mut out, 4);
    // E1 (intentionally opposite edge V2-V3! slot 17, v2=18, v3=19)
    push_class_ref(&mut out, 10);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 6);
    push_class_ref(&mut out, 12);
    push_preamble(&mut out, true);
    push_vec3(&mut out, [10.0, 10.0, 0.0]);
    push_class_ref(&mut out, 12);
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 10.0, 0.0]);
    push_u16(&mut out, 16);
    // E2: V1-V2 (slot 20)
    push_class_ref(&mut out, 10);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 6);
    push_u16(&mut out, 14);
    push_u16(&mut out, 18);
    push_u16(&mut out, 16);
    // E3: V3-V0 (slot 21)
    push_class_ref(&mut out, 10);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 6);
    push_u16(&mut out, 19);
    push_u16(&mut out, 13);
    push_u16(&mut out, 16);
    // CSectionPlane (class 22, obj 23)
    push_new_class(&mut out, 1, "CSectionPlane");
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 6);
    for c in [0.0, 0.0, -1.0, 5.0] {
        push_f64(&mut out, c);
    }
    push_mfc_utf16(&mut out, "Sec1");
    push_mfc_utf16(&mut out, "1");

    // Root rels: 0 rels, active section plane = slot 23!
    push_u32(&mut out, 0);
    push_u16(&mut out, 23);

    // CShadowInfo
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    out.extend_from_slice(&[0, 0, 0, 0]);
    push_u32(&mut out, 80);
    push_u32(&mut out, 45);
    push_u8(&mut out, 0);

    // CPageList: 1 page (class 24 obj 25) with include_in_animation=false, transition=1.25, delay=3.5, active_section=23
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 12, "CViewPage");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Scene A");
    push_mfc_utf16(&mut out, "desc");
    push_u32(&mut out, 0x40); // active_sections list
    push_u32(&mut out, 1);
    push_u16(&mut out, 23);
    push_u8(&mut out, 0); // include_in_animation = false
    push_f64(&mut out, 1.25);
    push_f64(&mut out, 3.5);
    push_new_class(&mut out, 2, "CBackgroundImage"); // class 26 obj 27
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    push_new_class(&mut out, 3, "CDib"); // class 28 obj 29
    push_u32(&mut out, 4);
    push_u32(&mut out, 0);
    out.extend_from_slice(&[0; 16]);
    push_u8(&mut out, 1);
    push_f64(&mut out, 1.0);
    push_u32(&mut out, 0);
    out.extend_from_slice(&[0; 36]);
    push_u8(&mut out, 0);
    push_u8(&mut out, 0); // no png
    push_u16(&mut out, 25); // selected_page (editor UI state)

    // CSketchCS + post_axes
    push_preamble(&mut out, true);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
    }
    out.extend_from_slice(&[0; 68]);

    // CDimensionStyle (CSkFont cls 30 obj 31)
    push_preamble(&mut out, true);
    push_new_class(&mut out, 1, "CSkFont");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Arial");
    push_u16(&mut out, 0);
    push_u32(&mut out, 12);
    push_u8(&mut out, 0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 58]);
    // CTextStyle
    push_preamble(&mut out, true);
    push_u16(&mut out, 31);
    out.extend_from_slice(&[0; 22]);
    push_u16(&mut out, 31);
    // CFontManager + CLineStyleManager
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CSkpStyleManager (1 style with src_path + item 1013)
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 2, "CSkpStyle"); // class 32 obj 33
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0x44; 16]);
    push_mfc_utf16(&mut out, "styles/custom.style");
    push_u32(&mut out, 1);
    push_mfc_utf16(&mut out, "Custom");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 2);
    push_u32(&mut out, 1013);
    push_u32(&mut out, 0);
    out.extend_from_slice(&[0; 29]);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 7011);
    push_u32(&mut out, 1);
    push_u32(&mut out, 1);
    push_u8(&mut out, 0);
    push_u16(&mut out, 33); // active saved style (7011 = 0)
                            // Trailing unnamed working CSkpStyle (7011 = 1 -> model.working_style_xml)
    push_class_ref(&mut out, 32);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0x55; 16]);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 1);
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 1);
    push_u32(&mut out, 7011);
    push_u32(&mut out, 1);
    push_u32(&mut out, 1);
    push_u8(&mut out, 1);
    push_u8(&mut out, 0);
    // CWatermarkManager (1 watermark)
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CWatermark"); // class 34 obj 35
    push_preamble(&mut out, true);
    push_u8(&mut out, 1);
    push_mfc_utf16(&mut out, "wm.png");
    out.extend_from_slice(&[0; 29]);
    push_mfc_utf16(&mut out, "WM");
    push_class_ref(&mut out, 28); // obj 36 CDib
    push_u32(&mut out, 4);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    // Schemas (1 CSchemaZipFile preserving dir_path and schema_name)
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CSchemaZipFile");
    push_mfc_utf16(&mut out, "classifications/ifc");
    push_mfc_utf16(&mut out, "IFC 2x3");
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    let (model, losses) = decode_classic_fixture(&out);
    let root = model.root().unwrap();
    assert_eq!(root.curves.len(), 1);
    assert!(
        root.curves[0].closed,
        "scrambled 4-edge loop must walk as closed"
    );
    assert_eq!(root.section_planes.len(), 1);
    assert!(root.section_planes[0].active);
    assert!(root.active_section_plane.is_some());
    assert_eq!(model.scenes.len(), 1);
    assert!(!model.scenes[0].include_in_animation);
    assert_eq!(model.scenes[0].transition_time, Some(1.25));
    assert_eq!(model.scenes[0].delay_time, Some(3.5));
    assert_eq!(model.scenes[0].active_section_id, Some(23));
    assert_eq!(model.layer_folders.len(), 2);
    assert_eq!(model.layer_folders[0].name, "Folder A");
    assert!(model.layer_folders[0].visible);
    assert_eq!(model.layer_folders[1].name, "Sub B");
    assert!(!model.layer_folders[1].visible);
    assert_eq!(
        model.layers[0].folder,
        Some(crate::model::LayerFolderIdx(1))
    );
    assert_eq!(model.styles[0].path.as_deref(), Some("styles/custom.style"));
    assert_eq!(
        model.styles[0].properties.get("7011").map(String::as_str),
        Some("0")
    );
    assert!(
        model
            .working_style_xml
            .as_deref()
            .is_some_and(|xml| xml.contains("<item id=\"7011\"><variant>1</variant></item>")),
        "expected working_style_xml with 7011=1, got {:?}",
        model.working_style_xml
    );
    assert_eq!(model.classification_schemas.len(), 1);
    assert_eq!(model.classification_schemas[0].name, "IFC 2x3");
    assert_eq!(
        model.classification_schemas[0].member_path.as_deref(),
        Some("classifications/ifc")
    );
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::BackgroundImageSkipped.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::WatermarkSkipped.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleSketchySkipped.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::SchemaPayloadSkipped.matches(l)));
    assert!(
        !losses
            .iter()
            .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)),
        "unexpected stop loss: {losses:?}"
    );
}

#[test]
fn nested_three_level_attribute_array_preserved_in_model() {
    use super::objects::RawAttrValue;
    let mut bytes = Vec::new();
    for _ in 0..3 {
        push_u8(&mut bytes, 11);
        push_u32(&mut bytes, 1);
    }
    push_u8(&mut bytes, 4);
    push_u32(&mut bytes, 77);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ar = super::archive::Archive::new(&ctx, root, true, 20);
    let ty = ar.u8().unwrap();
    let raw = ar.read_typed_value(ty).unwrap();
    assert!(matches!(raw, RawAttrValue::Array(_)));
    let mut parsed = super::objects::ParsedClassic::default();
    let ac = ar
        .alloc_slot(super::objects::RawSlot::Obj {
            name: "CAttributeContainer".to_owned(),
            pid: 0,
            data: Box::new(super::objects::RawObject::AttrContainer {
                attrs: None,
                pid: 0,
                children: vec![2],
            }),
        })
        .unwrap();
    let _an = ar
        .alloc_slot(super::objects::RawSlot::Obj {
            name: "CAttributeNamed".to_owned(),
            pid: 0,
            data: Box::new(super::objects::RawObject::AttrNamed {
                attrs: None,
                pid: 0,
                name: "Dict".to_owned(),
                entries: vec![("Deep".to_owned(), raw)],
            }),
        })
        .unwrap();
    parsed.slots = ar.slots;
    parsed.model_attrs_slot = Some(ac);
    let model = super::convert::to_model(&ctx, parsed).unwrap();
    let d = &model.dicts(model.model_attr_dicts)[0];
    let mut cur = &model.dict_entries(d)[0].value;
    for _ in 0..3 {
        let crate::model::AttrValue::Array(span) = *cur else {
            panic!("expected nested array");
        };
        let items = model.attr_array(span);
        assert_eq!(items.len(), 1);
        cur = &items[0];
    }
    assert_eq!(cur, &crate::model::AttrValue::Int32(77));
}

#[test]
fn hostile_deep_nesting_huge_count_and_bad_backref_stop_cleanly() {
    // Corrupt the exact active_layer ref on CTextStyle/CDimensionLinear path by targeting
    // a dedicated minimal stream with an out-of-range back-ref (slot 9999) in ConnTarget.
    let mut bad_ref = build_custom_classic(&CustomV20Opts {
        with_dim_and_text: true,
        ..CustomV20Opts::default()
    });
    // Replace the first u16 0x7FFF extended ref target (v1_obj) with 9999.
    if let Some(i) = bad_ref.windows(2).position(|w| w == [0xFF, 0x7F]) {
        bad_ref[i + 2..i + 6].copy_from_slice(&9999_u32.to_le_bytes());
    }
    let (m_bad, l_bad) = decode_classic_fixture(&bad_ref);
    assert!(l_bad
        .iter()
        .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)));
    assert_eq!(m_bad.materials.len(), 1);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();

    // Deeply nested CLayerGroup stream directly through Archive (300 levels > default limit 256)
    let mut nest = Vec::new();
    push_u16(&mut nest, 0); // root attrs
    push_u8(&mut nest, 0); // root pid
    push_mfc_utf16(&mut nest, "root");
    push_u32(&mut nest, 1);
    push_new_class(&mut nest, 1, "CLayerGroup");
    for i in 0..300_usize {
        push_u16(&mut nest, 0);
        push_u8(&mut nest, 0);
        push_mfc_utf16(&mut nest, "g");
        if i + 1 < 300 {
            push_u32(&mut nest, 1);
            push_class_ref(&mut nest, 1);
        } else {
            push_u32(&mut nest, 0);
        }
    }
    let (ctx2, root2) = DecodeContext::from_root_bytes(&nest, &arena, &policy).unwrap();
    let mut ar2 = super::archive::Archive::new(&ctx2, root2, true, 20);
    let err = ar2.read_root_layer_group().unwrap_err();
    assert!(matches!(err, super::archive::WalkError::Stop { .. }));

    // Huge CDib count refused before allocation under small retained-byte limit
    let mut huge_dib = Vec::new();
    push_u32(&mut huge_dib, 4);
    push_u32(&mut huge_dib, u32::MAX);
    let mut tiny = DecodePolicy::service();
    tiny.limits.max_retained_bytes = 64;
    let (ctx3, root3) = DecodeContext::from_root_bytes(&huge_dib, &arena, &tiny).unwrap();
    let ar3 = super::archive::Archive::new(&ctx3, root3, true, 20);
    let res = ar3.check_count(u32::MAX, 1, "CDib image");
    assert!(matches!(res, Err(super::archive::WalkError::Stop { .. })));

    // Tiny retained-byte limit refuses before allocating a string payload.
    let mut big_str = Vec::new();
    big_str.extend_from_slice(&[0xFF, 0xFE, 0xFF, 100]);
    big_str.extend(std::iter::repeat_n(0_u8, 200));
    let (ctx4, root4) = DecodeContext::from_root_bytes(&big_str, &arena, &tiny).unwrap();
    let mut ar4 = super::archive::Archive::new(&ctx4, root4, true, 20);
    let err4 = ar4.cstring().unwrap_err();
    assert!(matches!(
        err4,
        super::archive::WalkError::Fatal(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

#[test]
fn v3_scene_inline_camera_and_animation_flag() {
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{3.0.1}");
    out.extend_from_slice(&[0x66; 16]);
    push_mfc_utf16(&mut out, "v3.skp");
    push_u32(&mut out, 1_700_000_000);
    out.extend_from_slice(&VERSION_MAP_MARKER);
    for (cls, ver) in [
        ("CLayer", 1_u32),
        ("CRenderingOptions", 22),
        ("CSkFont", 0),
        ("CTextStyle", 2),
        (VERSION_MAP_TERMINATOR, 0),
    ] {
        push_mfc_utf16(&mut out, cls);
        push_u32(&mut out, ver);
    }
    push_u32(&mut out, 1);
    push_u32(&mut out, 1200);
    push_u16(&mut out, 0);
    push_u32(&mut out, 1);
    out.extend_from_slice(&[0; 3]);
    push_mfc_utf16(&mut out, "");
    // inline v3 camera (129 bytes)
    push_vec3(&mut out, [0.0, -5.0, 5.0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 100.0);
    push_u8(&mut out, 1);
    push_f64(&mut out, 35.0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 24]);
    // RO@22 + post_ro(4) + CComponent(7 + layer 0)
    out.extend_from_slice(&[0; 125 + 4]);
    push_draw_base_v4(&mut out, 0, 0, 0, 0, 0);
    // CMaterialManager + CLayerManager + CDefinitionList + RootEntities + RootRels
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CShadowInfo
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    out.extend_from_slice(&[0; 4]);
    push_u32(&mut out, 80);
    push_u32(&mut out, 45);
    push_u8(&mut out, 0);
    // CPageList: 1 v3 page with inline camera (flags=0x01) and tr=[0, 1]
    push_u32(&mut out, 1);
    push_new_class(&mut out, 2, "CViewPage");
    push_mfc_utf16(&mut out, "V3Scene");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0x01);
    push_vec3(&mut out, [1.0, 2.0, 3.0]);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 50.0);
    push_u8(&mut out, 0);
    push_f64(&mut out, 30.0);
    push_f64(&mut out, 12.0);
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&[0, 1]); // include_in_animation = false
    push_u16(&mut out, 0);
    // CSketchCS(3 + 7 + 96) + post_axes(61) + SUOptionsManager + 4
    out.extend_from_slice(&[0; 3 + 7 + 96 + 61]);
    push_u32(&mut out, 3);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    // CDimensionStyle (CSkFont cls 5 obj 6)
    push_new_class(&mut out, 0, "CSkFont");
    push_mfc_utf16(&mut out, "Arial");
    out.extend_from_slice(&[0; 6 + 58]);
    // CTextStyle
    push_u16(&mut out, 6);
    out.extend_from_slice(&[0; 18]);
    // CFontManager
    push_u32(&mut out, 0);

    let (model, losses) = decode_classic_fixture(&out);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(model.scenes.len(), 1);
    assert!(!model.scenes[0].include_in_animation);
    let cam = model.scenes[0].camera.as_ref().expect("inline v3 camera");
    assert_eq!(cam.eye, [1.0, 2.0, 3.0]);
    assert!(!cam.perspective);
}
