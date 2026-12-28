// SPDX-License-Identifier: Apache-2.0
//! Unit tests for classic MFC section, entity, curve, scene, and hostile-stream decoding.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

use super::{
    build_custom_classic, build_synthetic_v20_triangle, decode_classic_fixture, push_class_ref,
    push_draw_base_v4, push_draw_base_v5, push_f64, push_new_class, push_preamble, push_u16,
    push_u32, push_u64, push_u8, push_vec3, CustomV20Opts,
};
use crate::classic::{
    parse_header, read_model, scan_structure, ClassicThumbnail, VERSION_MAP_MARKER,
    VERSION_MAP_TERMINATOR,
};
use crate::container::{parse_preamble, PreambleOutcome};
use crate::loss::SkpLossCode;
use crate::model::{DefinitionKind, DimensionKind, InstanceKind, SkpFamily};
use crate::test_support::{build_classic_skp, minimal_png, push_mfc_utf16, ClassicFixture};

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
    let ClassicThumbnail::Image {
        view: extracted,
        mime,
    } = scanned.thumbnail
    else {
        panic!("expected PNG thumbnail");
    };
    assert_eq!(mime, "image/png");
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
    let model = read_model(&ctx, root, &header, &preamble.version, &mut losses).unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(model.metadata.family, SkpFamily::Classic);
    assert_eq!(model.metadata.units_name.as_deref(), Some("Millimeter"));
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
    use crate::classic::archive::Archive;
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
    let mut ar = Archive::new(&ctx, root, 20);
    let first = ar.u8().unwrap();
    let value = ar.read_typed_value(first).unwrap();
    let mut cur = &value;
    let mut levels = 0_usize;
    while let crate::classic::objects::RawAttrValue::Array(items) = cur {
        assert_eq!(items.len(), 1);
        levels += 1;
        cur = &items[0];
    }
    assert_eq!(levels, depth);
    assert!(matches!(
        cur,
        crate::classic::objects::RawAttrValue::Int32(99)
    ));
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
    let model = read_model(&ctx, root, &header, &preamble.version, &mut losses).unwrap();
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
    let model = read_model(&ctx, root, &header, &preamble.version, &mut losses).unwrap();
    assert_eq!(losses.len(), 1);
    assert!(SkpLossCode::ModelStreamUnreadable.matches(&losses[0]));
    assert_eq!(model.materials.len(), 1);
    assert_eq!(model.layers.len(), 1);
    assert_eq!(model.root().unwrap().faces.len(), 1);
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
            ("Glass".to_owned(), [40, 120, 200, 255], 0.25, true),
            ("Metal".to_owned(), [100, 110, 120, 0], 0.5, false),
        ],
        ..CustomV20Opts::default()
    });
    let (model, losses) = decode_classic_fixture(&bytes);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(model.materials.len(), 2);
    let glass = &model.materials[0];
    assert!(glass.use_alpha);
    assert!((glass.alpha.unwrap() - 0.75).abs() < 1e-12);
    assert_eq!(glass.color.unwrap().a, 191);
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
    assert_eq!(fuv.samples[0], ([3.0, 4.0, 0.0], [1.0, 2.0, 1.0]));
    assert_eq!(fuv.samples[1], ([7.0, 8.0, 0.0], [5.0, 6.0, 1.0]));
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
    assert_eq!(dim.offset, Some(-12.5));
    assert_eq!(dim.radial_angle, Some(1.25));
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
    assert!((arc.radius - 6.0).abs() < 1e-12);
    assert!((arc.minor_radius.unwrap() - 4.0).abs() < 1e-12);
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
    let ordered = root.curves[0].edges.slice(&root.curve_edges);
    assert_eq!(
        ordered.len(),
        4,
        "scrambled 4-edge loop must keep all edges"
    );
    assert_eq!(root.section_planes.len(), 1);
    assert!(root.section_planes[0].active);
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
    assert_eq!(
        model
            .working_style_properties
            .as_ref()
            .and_then(|p| p.get("7011"))
            .map(String::as_str),
        Some("1"),
        "expected working_style_properties with 7011=1, got {:?}",
        model.working_style_properties
    );
    assert_eq!(model.classification_schemas.len(), 1);
    assert_eq!(model.classification_schemas[0].name, "IFC 2x3");
    assert_eq!(
        model.classification_schemas[0].dir_path.as_deref(),
        Some("classifications/ifc")
    );
    assert_eq!(model.classification_schemas[0].member_path, None);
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
    use crate::classic::objects::RawAttrValue;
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
    let mut ar = crate::classic::archive::Archive::new(&ctx, root, 20);
    let ty = ar.u8().unwrap();
    let raw = ar.read_typed_value(ty).unwrap();
    assert!(matches!(raw, RawAttrValue::Array(_)));
    let mut parsed = crate::classic::objects::ParsedClassic::default();
    let ac = ar
        .alloc_slot(crate::classic::objects::RawSlot::Obj {
            name: "CAttributeContainer".to_owned(),
            pid: 0,
            data: Box::new(crate::classic::objects::RawObject::AttrContainer {
                attrs: None,
                pid: 0,
                children: vec![2],
            }),
        })
        .unwrap();
    let _an = ar
        .alloc_slot(crate::classic::objects::RawSlot::Obj {
            name: "CAttributeNamed".to_owned(),
            pid: 0,
            data: Box::new(crate::classic::objects::RawObject::AttrNamed {
                attrs: None,
                pid: 0,
                name: "Dict".to_owned(),
                entries: vec![("Deep".to_owned(), raw)],
            }),
        })
        .unwrap();
    parsed.slots = ar.slots;
    parsed.model_attrs_slot = Some(ac);
    let mut losses = Vec::new();
    let model = crate::classic::convert::to_model(&ctx, parsed, &mut losses).unwrap();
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
    let mut ar2 = crate::classic::archive::Archive::new(&ctx2, root2, 20);
    let err = ar2.read_root_layer_group().unwrap_err();
    assert!(matches!(
        err,
        crate::classic::archive::WalkError::Stop { .. }
    ));

    // Huge CDib count refused before allocation under small retained-byte limit
    let mut huge_dib = Vec::new();
    push_u32(&mut huge_dib, 4);
    push_u32(&mut huge_dib, u32::MAX);
    let mut tiny = DecodePolicy::service();
    tiny.limits.max_retained_bytes = 64;
    let (ctx3, root3) = DecodeContext::from_root_bytes(&huge_dib, &arena, &tiny).unwrap();
    let ar3 = crate::classic::archive::Archive::new(&ctx3, root3, 20);
    let res = ar3.check_count(u32::MAX, 1, "CDib image");
    assert!(matches!(
        res,
        Err(crate::classic::archive::WalkError::Stop { .. })
    ));

    // Tiny retained-byte limit refuses before allocating a string payload.
    let mut big_str = Vec::new();
    big_str.extend_from_slice(&[0xFF, 0xFE, 0xFF, 100]);
    big_str.extend(std::iter::repeat_n(0_u8, 200));
    let (ctx4, root4) = DecodeContext::from_root_bytes(&big_str, &arena, &tiny).unwrap();
    let mut ar4 = crate::classic::archive::Archive::new(&ctx4, root4, 20);
    let err4 = ar4.cstring().unwrap_err();
    assert!(matches!(
        err4,
        crate::classic::archive::WalkError::Fatal(cadmpeg_core::CodecError::ResourceLimit(_))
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
    // inline v3 camera (129 bytes): eye, unit look direction, up
    push_vec3(&mut out, [0.0, -5.0, 5.0]);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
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
    // CPageList: 1 v3 page with inline camera (flags=0x01, unit look dir +Y) and tr=[0, 1]
    push_u32(&mut out, 1);
    push_new_class(&mut out, 2, "CViewPage");
    push_mfc_utf16(&mut out, "V3Scene");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0x01);
    push_vec3(&mut out, [1.0, 2.0, 3.0]);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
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
    assert_eq!(cam.target, [1.0, 3.0, 3.0]);
    assert!(!cam.perspective);
}
