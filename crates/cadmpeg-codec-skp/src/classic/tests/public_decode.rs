// SPDX-License-Identifier: Apache-2.0
//! Public `SkpCodec::decode` regression tests for classic MFC `SketchUp` files.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::{
    build_synthetic_v20_triangle, decode_classic_fixture, push_class_ref, push_draw_base_v4,
    push_draw_base_v5, push_f64, push_new_class, push_preamble, push_u16, push_u32, push_u64,
    push_u8, push_vec3,
};
use crate::classic::{VERSION_MAP_MARKER, VERSION_MAP_TERMINATOR};
use crate::loss::SkpLossCode;
use crate::test_support::push_mfc_utf16;
use crate::SkpCodec;

#[test]
fn public_decode_classic_v20_end_to_end_ir() {
    use cadmpeg_ir::design::units::UnitSymbol;
    use cadmpeg_ir::drawings::DrawingDefinition;

    let bytes = build_synthetic_v20_triangle(&[], None);
    let mut cursor = Cursor::new(&bytes);
    let decoded = SkpCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("public decode succeeds");
    let ir = decoded.ir();
    assert!(decoded.report().losses.iter().all(|l| {
        !SkpLossCode::ModelStreamUnreadable.matches(l) && !SkpLossCode::LayerFolderCycle.matches(l)
    }));
    let source = ir.source.as_ref().expect("source meta");
    assert!(source
        .attributes
        .iter()
        .any(|(k, v)| k.as_str() == "skp.format" && v == "classic"));
    assert!(source
        .attributes
        .iter()
        .any(|(k, v)| k.as_str() == "skp.version" && v == "20.1.1"));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 3);
    assert_eq!(ir.geometry.vertices.len(), 3);
    assert_eq!(ir.model.assets.len(), 1);
    assert!(ir
        .model
        .appearances
        .iter()
        .any(|a| a.name.as_deref() == Some("Brick")));
    assert!(ir
        .model
        .presentation_layers
        .iter()
        .any(|l| l.name == "Layer0"));
    assert_eq!(
        ir.model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::Mm)
    );
    assert!(ir
        .model
        .drawings
        .iter()
        .any(|d| matches!(d.definition, DrawingDefinition::View(_))));
}

#[test]
fn public_decode_cyclic_and_dag_layer_folders_terminate_with_loss() {
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{20.0.1}");
    out.extend_from_slice(&[0x31; 16]);
    push_mfc_utf16(&mut out, "cycle.skp");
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
    // CCamera class 3, obj 4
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
    // RO + post_ro + CComponent + CMaterialManager + CLayerManager
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0; 213 + 8]);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // Root CLayerGroup: FolderA (class 5, obj 6) self-references slot 6 and FolderB (obj 7) shares slot 6.
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 2);
    push_new_class(&mut out, 1, "CLayerGroup");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "FolderA");
    push_u32(&mut out, 1);
    push_u16(&mut out, 6); // self-cycle
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_class_ref(&mut out, 5);
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "FolderB");
    push_u32(&mut out, 1);
    push_u16(&mut out, 6); // DAG back-ref
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_u32(&mut out, 0); // def_count
    push_u32(&mut out, 0); // root_count
    push_u32(&mut out, 0); // rel_count
    push_u16(&mut out, 0);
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
    out.extend_from_slice(&[0; 4]);
    push_u32(&mut out, 80);
    push_u32(&mut out, 45);
    push_u8(&mut out, 0);
    // CPageList + CSketchCS + post_axes
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
    }
    out.extend_from_slice(&[0; 68]);
    // CDimensionStyle (CSkFont cls 8 obj 9) + CTextStyle + CFontManager + CLineStyleManager
    push_preamble(&mut out, true);
    push_new_class(&mut out, 1, "CSkFont");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Arial");
    push_u16(&mut out, 0);
    push_u32(&mut out, 12);
    push_u8(&mut out, 0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 58]);
    push_preamble(&mut out, true);
    push_u16(&mut out, 9);
    out.extend_from_slice(&[0; 22]);
    push_u16(&mut out, 9);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CSkpStyleManager + CWatermarkManager + Schemas + EOF word
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 1);
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    let mut cursor = Cursor::new(&out);
    let decoded = SkpCodec
        .decode(&mut cursor, &DecodeOptions::default())
        .expect("cyclic layer folders decode cleanly");
    assert!(
        decoded
            .report()
            .losses
            .iter()
            .any(|l| SkpLossCode::LayerFolderCycle.matches(l)),
        "expected LayerFolderCycle loss, got {:?}",
        decoded.report().losses
    );
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)),
        "unexpected stop loss: {:?}",
        decoded.report().losses
    );
}

#[test]
fn public_decode_backref_attr_clones_respect_retained_budget() {
    use crate::classic::objects::{ParsedClassic, RawAttrValue, RawObject, RawSlot};

    let arena = DecodeArena::new();
    let mut tiny = DecodePolicy::service();
    tiny.limits.max_retained_bytes = 512;
    let payload = [0_u8; 8];
    let (ctx, _root) = DecodeContext::from_root_bytes(&payload, &arena, &tiny).unwrap();

    // One shared CAttributeNamed holding a 120-byte string referenced 10 times from one container.
    let mut slots = vec![RawSlot::Obj {
        name: "CAttributeNamed".to_owned(),
        pid: 0,
        data: Box::new(RawObject::AttrNamed {
            attrs: None,
            pid: 0,
            name: "SharedDict".to_owned(),
            entries: vec![("k".to_owned(), RawAttrValue::String("x".repeat(120)))],
        }),
    }];
    slots.push(RawSlot::Obj {
        name: "CAttributeContainer".to_owned(),
        pid: 0,
        data: Box::new(RawObject::AttrContainer {
            attrs: None,
            pid: 0,
            children: vec![1; 10],
        }),
    });
    let parsed = ParsedClassic {
        version: "20.0.1".to_owned(),
        model_attrs_slot: Some(2),
        slots,
        ..ParsedClassic::default()
    };
    let mut losses = Vec::new();
    let err = crate::classic::convert::to_model(&ctx, parsed, &mut losses).unwrap_err();
    assert!(
        matches!(err, cadmpeg_core::CodecError::ResourceLimit(_)),
        "expected ResourceLimit on cloned back-ref attributes, got {err:?}"
    );
}

fn build_classic_with_def_behaviour(major: u32, beh: &[u8]) -> Vec<u8> {
    let has_pid = major >= 17;
    let has_preamble = major >= 4;
    let ro_ver = if major >= 17 { 39_u32 } else { 25 };
    let ro_len = if major >= 17 { 213_usize } else { 129 };
    let c_entity_ver = if has_pid { 5_u32 } else { 3 };
    let c_lm_ver = if major >= 20 { 7_u32 } else { 3 };
    let c_cam_ver = if major >= 6 { 5_u32 } else { 4 };
    let c_layer_ver = if major >= 19 { 3_u32 } else { 2 };
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, &format!("{{{major}.0.1}}"));
    out.extend_from_slice(&[0x32; 16]);
    push_mfc_utf16(&mut out, "beh.skp");
    push_u32(&mut out, 1_700_000_000);
    out.extend_from_slice(&VERSION_MAP_MARKER);
    for (cls, ver) in [
        ("CAttributeNamed", u32::from(major >= 7)),
        ("CCamera", c_cam_ver),
        ("CDib", 3),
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
    out.extend(std::iter::repeat_n(0_u8, if major >= 17 { 7 } else { 6 }));
    if major >= 7 {
        push_u32(&mut out, 0);
    }
    push_mfc_utf16(&mut out, "");
    if major >= 7 {
        push_u32(&mut out, 3);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
        push_u16(&mut out, 0);
    }
    // CCamera class 3 obj 4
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
    // CMaterialManager + CLayerManager
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    if has_preamble {
        push_preamble(&mut out, has_pid);
    }
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    if c_lm_ver >= 7 {
        push_preamble(&mut out, has_pid);
        push_mfc_utf16(&mut out, "");
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u8(&mut out, 0);
    }
    // CDefinitionList: 1 CComponentDefinition (class 5, obj 6)
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CComponentDefinition");
    push_preamble(&mut out, has_pid);
    let base_len = if major >= 17 {
        22
    } else if major >= 5 {
        20
    } else {
        19
    };
    out.extend(std::iter::repeat_n(0_u8, base_len));
    push_u32(&mut out, 0); // layers
    push_u16(&mut out, 0); // active_layer
    if c_lm_ver >= 7 {
        push_preamble(&mut out, has_pid);
        push_mfc_utf16(&mut out, "");
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u8(&mut out, 0);
    }
    push_u32(&mut out, 0); // def word
    push_u32(&mut out, 0); // entities
    push_u32(&mut out, 0); // rels
    push_u16(&mut out, 0); // active_section
    out.extend_from_slice(&[0x41; 16]);
    push_mfc_utf16(&mut out, "Comp");
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    out.extend_from_slice(beh);
    push_u32(&mut out, 0); // Component
    push_u16(&mut out, 0); // null CThumbnail
                           // RootEntities + RootRels + CShadowInfo + CPageList + CSketchCS + post_axes
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, has_pid);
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
    push_preamble(&mut out, has_pid);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, has_pid);
    if major < 17 {
        push_u8(&mut out, 0);
    }
    push_preamble(&mut out, has_pid);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
    }
    out.extend(std::iter::repeat_n(0_u8, if major >= 7 { 68 } else { 63 }));
    if major < 7 {
        push_u32(&mut out, 3);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
    }
    push_preamble(&mut out, has_pid);
    push_new_class(&mut out, u16::from(major >= 6), "CSkFont");
    push_preamble(&mut out, has_pid);
    push_mfc_utf16(&mut out, "Arial");
    if major >= 6 {
        push_u16(&mut out, 0);
        push_u32(&mut out, 12);
        push_u8(&mut out, 0);
        push_f64(&mut out, 10.0);
    } else {
        out.extend_from_slice(&[0; 6]);
    }
    out.extend_from_slice(&[0; 58]);
    push_preamble(&mut out, has_pid);
    push_u16(&mut out, 8);
    out.extend(std::iter::repeat_n(0_u8, if major >= 6 { 22 } else { 18 }));
    if major >= 6 {
        push_u16(&mut out, 8);
    }
    push_preamble(&mut out, has_pid);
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
fn public_decode_behaviour_offsets_and_unverified_loss() {
    // v4: offset 0 is not is_2d; offset 27 is cuts_opening; offset 33 bit 0x01 is always_face_camera.
    let mut beh_v4 = [0_u8; 34];
    beh_v4[0] = 1;
    beh_v4[27] = 1;
    beh_v4[33] = 0x01;
    let bytes_v4 = build_classic_with_def_behaviour(4, &beh_v4);
    let mut cur4 = Cursor::new(&bytes_v4);
    let dec4 = SkpCodec
        .decode(&mut cur4, &DecodeOptions::default())
        .expect("v4 behaviour decode succeeds");
    assert!(
        !dec4
            .report()
            .losses
            .iter()
            .any(|l| SkpLossCode::BehaviourUnverified.matches(l)),
        "verified v4 fields must not emit BehaviourUnverified: {:?}",
        dec4.report().losses
    );
    let attrs4 = &dec4.ir().model.attributes;
    assert!(attrs4
        .iter()
        .any(|a| a.name == "skp.behaviour.cuts_opening"));
    assert!(attrs4
        .iter()
        .any(|a| a.name == "skp.behaviour.always_face_camera"));
    assert!(!attrs4.iter().any(|a| a.name == "skp.behaviour.is_2d"));

    // v20: offset 29 is is_2d (not snap_to); offset 34 bit 0x02 is shadows_face_sun; tail u32 is no_scale_mask.
    let mut beh_v20 = [0_u8; 39];
    beh_v20[29] = 1;
    beh_v20[34] = 0x02;
    beh_v20[35..39].copy_from_slice(&0x7F_u32.to_le_bytes());
    let bytes_v20 = build_classic_with_def_behaviour(20, &beh_v20);
    let mut cur20 = Cursor::new(&bytes_v20);
    let dec20 = SkpCodec
        .decode(&mut cur20, &DecodeOptions::default())
        .expect("v20 behaviour decode succeeds");
    assert!(
        dec20
            .report()
            .losses
            .iter()
            .any(|l| SkpLossCode::BehaviourUnverified.matches(l)),
        "unverified v20 behaviour fields must emit BehaviourUnverified: {:?}",
        dec20.report().losses
    );
    let attrs20 = &dec20.ir().model.attributes;
    assert!(attrs20.iter().any(|a| a.name == "skp.behaviour.is_2d"));
    assert!(!attrs20.iter().any(|a| a.name == "skp.behaviour.snap_to"));
    assert!(attrs20
        .iter()
        .any(|a| a.name == "skp.behaviour.shadows_face_sun"));
    assert!(attrs20
        .iter()
        .any(|a| a.name == "skp.behaviour.no_scale_mask"));
}

#[test]
fn public_decode_unknown_rendering_options_schema_keeps_prefix_with_loss() {
    let mut bytes = build_synthetic_v20_triangle(&[], None);
    // Replace CRenderingOptions schema version 39 (little-endian u32) right after its UTF-16LE name.
    let mut needle = Vec::new();
    push_mfc_utf16(&mut needle, "CRenderingOptions");
    let pos = bytes
        .windows(needle.len())
        .position(|w| w == needle.as_slice())
        .expect("CRenderingOptions version-map entry");
    bytes[pos + needle.len()..pos + needle.len() + 4].copy_from_slice(&99_u32.to_le_bytes());

    let mut cur = Cursor::new(&bytes);
    let decoded = SkpCodec
        .decode(&mut cur, &DecodeOptions::default())
        .expect("unknown RO schema keeps prefix instead of aborting file");
    let losses = &decoded.report().losses;
    assert!(
        losses
            .iter()
            .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)
                && l.message.contains("CRenderingOptions@v99")),
        "expected ModelStreamUnreadable naming CRenderingOptions@v99, got {losses:?}"
    );
    assert_eq!(decoded.ir().model.assets.len(), 1);
    assert_eq!(decoded.ir().model.drawings.len(), 1);
}

#[test]
fn public_decode_yard_unit_schema_dir_only_and_sniffed_jpeg_texture_mime() {
    use cadmpeg_ir::design::units::UnitSymbol;

    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{20.0.1}");
    out.extend_from_slice(&[0x35; 16]);
    push_mfc_utf16(&mut out, "parity.skp");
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
    // SUOptionsManager with LengthUnit = 5 (Yard)
    push_u32(&mut out, 3);
    push_u32(&mut out, 1);
    push_mfc_utf16(&mut out, "UnitsOptions");
    push_mfc_utf16(&mut out, "LengthUnit");
    push_u8(&mut out, 4);
    push_u32(&mut out, 5);
    push_mfc_utf16(&mut out, "");
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    // CCamera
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
    // CMaterialManager with textured material whose CDib declares PNG (4) but stores JPEG magic.
    let fake_jpeg = [0xFF_u8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F'];
    push_preamble(&mut out, true);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 12, "CMaterial");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "SniffedTex");
    push_u8(&mut out, 1); // has_tex
    push_preamble(&mut out, true);
    push_new_class(&mut out, 3, "CDib");
    push_u32(&mut out, 4); // declares PNG
    push_u32(&mut out, u32::try_from(fake_jpeg.len()).unwrap());
    out.extend_from_slice(&fake_jpeg);
    push_f64(&mut out, 12.0);
    push_f64(&mut out, 12.0);
    push_mfc_utf16(&mut out, "tile.jpg");
    out.extend_from_slice(&[100, 120, 140, 255, 0, 101, 121, 141, 255]);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 1);
    push_u32(&mut out, 0);
    push_f64(&mut out, 0.0);
    push_u8(&mut out, 0);
    push_u16(&mut out, 0);
    // CLayerManager + root CLayerGroup + defs + root entities + rels
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CShadowInfo + CPageList + CSketchCS + post_axes
    push_preamble(&mut out, true);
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
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
    }
    out.extend_from_slice(&[0; 68]);
    // CDimensionStyle + CTextStyle + CFontManager + CLineStyleManager
    push_preamble(&mut out, true);
    push_new_class(&mut out, 1, "CSkFont");
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Arial");
    push_u16(&mut out, 0);
    push_u32(&mut out, 12);
    push_u8(&mut out, 0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 58]);
    push_preamble(&mut out, true);
    push_u16(&mut out, 10);
    out.extend_from_slice(&[0; 22]);
    push_u16(&mut out, 10);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    // CSkpStyleManager + CWatermarkManager + Schemas + EOF word
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 1);
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CSchemaZipFile");
    push_mfc_utf16(&mut out, "schemas/dir");
    push_mfc_utf16(&mut out, "SampleSchema");
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    let (model, losses) = decode_classic_fixture(&out);
    assert!(
        !losses
            .iter()
            .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)),
        "unexpected stop loss: {losses:?}"
    );
    assert_eq!(model.metadata.units_name.as_deref(), Some("Yard"));
    assert_eq!(model.classification_schemas.len(), 1);
    assert_eq!(
        model.classification_schemas[0].dir_path.as_deref(),
        Some("schemas/dir")
    );
    assert_eq!(model.classification_schemas[0].member_path, None);
    let tex = model.materials[0].texture.as_ref().expect("texture");
    assert_eq!(tex.mime.as_deref(), Some("image/jpeg"));

    let mut cur = Cursor::new(&out);
    let decoded = SkpCodec
        .decode(&mut cur, &DecodeOptions::default())
        .expect("public decode succeeds");
    assert_eq!(
        decoded.ir().model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::Yd)
    );
}

#[test]
fn public_decode_layer_mid_deterministic_across_v3_v4_v20() {
    for major in [3_u32, 4, 20] {
        let has_pid = major >= 17;
        let has_preamble = major >= 4;
        let ro_ver = if major >= 17 {
            39_u32
        } else if major >= 4 {
            25
        } else {
            22
        };
        let ro_len = if major >= 17 {
            213_usize
        } else if major >= 4 {
            129
        } else {
            125
        };
        let c_lm_ver = if major >= 20 { 7_u32 } else { 3 };
        let c_cam_ver = if major >= 6 { 5_u32 } else { 4 };
        let mut out = Vec::new();
        push_mfc_utf16(&mut out, "SketchUp Model");
        push_mfc_utf16(&mut out, &format!("{{{major}.0.1}}"));
        out.extend_from_slice(&[0x36; 16]);
        push_mfc_utf16(&mut out, "layer.skp");
        push_u32(&mut out, 1_700_000_000);
        out.extend_from_slice(&VERSION_MAP_MARKER);
        for (cls, ver) in [
            ("CCamera", if major >= 4 { c_cam_ver } else { 0 }),
            ("CEntity", if has_pid { 5 } else { 3 }),
            (
                "CLayer",
                if major >= 19 {
                    3
                } else if major >= 4 {
                    2
                } else {
                    1
                },
            ),
            ("CLayerManager", c_lm_ver),
            ("CRenderingOptions", ro_ver),
            ("CSkFont", u32::from(major >= 6)),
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
        out.extend(std::iter::repeat_n(
            0_u8,
            if major >= 17 {
                7
            } else if major >= 4 {
                6
            } else {
                3
            },
        ));
        if major >= 7 {
            push_u32(&mut out, 0);
        }
        push_mfc_utf16(&mut out, "");
        if major >= 7 {
            push_u32(&mut out, 3);
            push_u32(&mut out, 0);
            push_u16(&mut out, 0);
            push_u16(&mut out, 0);
        }
        if major < 4 {
            push_vec3(&mut out, [0.0, -5.0, 5.0]);
            push_vec3(&mut out, [0.0, 1.0, 0.0]);
            push_vec3(&mut out, [0.0, 0.0, 1.0]);
            push_f64(&mut out, 1.0);
            push_f64(&mut out, 100.0);
            push_u8(&mut out, 1);
            push_f64(&mut out, 35.0);
            push_f64(&mut out, 10.0);
            out.extend_from_slice(&[0; 24]);
        } else {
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
        }
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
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
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        push_u32(&mut out, 1);
        push_new_class(
            &mut out,
            if major >= 19 {
                3
            } else if major >= 4 {
                2
            } else {
                1
            },
            "CLayer",
        );
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        push_mfc_utf16(&mut out, "HiddenTag");
        if major >= 17 {
            out.extend_from_slice(&[1, 0, 0, 0x03, 0x34, 0x12]);
        } else if major >= 4 {
            out.extend_from_slice(&[1, 0, 0]);
        } else {
            out.push(1);
        }
        push_mfc_utf16(&mut out, "Layer_HiddenTag");
        push_u16(&mut out, 0x0100);
        out.extend_from_slice(&[200, 100, 50, 255]);
        push_mfc_utf16(&mut out, "");
        out.extend(std::iter::repeat_n(0_u8, if major < 4 { 17 } else { 21 }));
        if major >= 19 {
            push_u16(&mut out, 0);
        }
        push_u16(&mut out, 0);
        if c_lm_ver >= 7 {
            push_preamble(&mut out, has_pid);
            push_mfc_utf16(&mut out, "");
            push_u32(&mut out, 0);
            push_u32(&mut out, 0);
            push_u8(&mut out, 0);
        }
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u32(&mut out, 0);
        push_u16(&mut out, 0);
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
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
        for _ in 0..4 {
            push_vec3(&mut out, [0.0, 0.0, 0.0]);
        }
        out.extend(std::iter::repeat_n(
            0_u8,
            if major >= 7 {
                68
            } else if major >= 4 {
                63
            } else {
                61
            },
        ));
        if major < 7 {
            push_u32(&mut out, 3);
            push_u32(&mut out, 0);
            push_u32(&mut out, 0);
        }
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        let font_slot = if major < 4 { 6_u16 } else { 8_u16 };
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
        out.extend_from_slice(&[0; 58]);
        if has_preamble {
            push_preamble(&mut out, has_pid);
        }
        push_u16(&mut out, font_slot);
        out.extend(std::iter::repeat_n(0_u8, if major >= 6 { 22 } else { 18 }));
        if major >= 6 {
            push_u16(&mut out, font_slot);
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
        }
        if major >= 14 {
            push_u32(&mut out, 0);
        }
        if major >= 18 {
            push_u32(&mut out, 1);
        }

        let mut cur = Cursor::new(&out);
        let decoded = SkpCodec
            .decode(&mut cur, &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)),
            "major={major} unexpected stop loss: {:?}",
            decoded.report().losses
        );
        let tag = decoded
            .ir()
            .model
            .presentation_layers
            .iter()
            .find(|l| l.name == "HiddenTag")
            .expect("HiddenTag layer emitted");
        assert_eq!(
            tag.visible,
            Some(false),
            "major={major} must decode hidden=1"
        );
    }
}

#[test]
fn utf16_cstring_charges_three_bytes_per_code_unit() {
    let mut bytes = vec![0xFF, 0xFE, 0xFF, 20];
    for _ in 0..20 {
        bytes.extend_from_slice(&0x4E2D_u16.to_le_bytes());
    }
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    // 20 UTF-16 code units = 40 raw bytes, but 60 UTF-8 bytes; cap at 50 must refuse.
    policy.limits.max_retained_bytes = 50;
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut ar = crate::classic::archive::Archive::new(&ctx, root, 20);
    let err = ar.cstring().unwrap_err();
    assert!(matches!(
        err,
        crate::classic::archive::WalkError::Fatal(cadmpeg_core::CodecError::ResourceLimit(_))
    ));
}

#[test]
fn public_decode_v3_inline_camera_uses_unit_look_direction() {
    use cadmpeg_ir::drawings::DrawingDefinition;

    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{3.0.1}");
    out.extend_from_slice(&[0x67; 16]);
    push_mfc_utf16(&mut out, "v3cam.skp");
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
    // Start camera: eye=(10, 20, 30), dir=(0, 1, 0), up=(0, 0, 1)
    push_vec3(&mut out, [10.0, 20.0, 30.0]);
    push_vec3(&mut out, [0.0, 1.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 100.0);
    push_u8(&mut out, 1);
    push_f64(&mut out, 35.0);
    push_f64(&mut out, 10.0);
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&[0; 125 + 4]);
    push_draw_base_v4(&mut out, 0, 0, 0, 0, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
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
    // Scene camera: eye=(1, 2, 3), dir=(1, 0, 0), up=(0, 0, 1)
    push_u32(&mut out, 1);
    push_new_class(&mut out, 2, "CViewPage");
    push_mfc_utf16(&mut out, "LookScene");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0x01);
    push_vec3(&mut out, [1.0, 2.0, 3.0]);
    push_vec3(&mut out, [1.0, 0.0, 0.0]);
    push_vec3(&mut out, [0.0, 0.0, 1.0]);
    push_f64(&mut out, 1.0);
    push_f64(&mut out, 50.0);
    push_u8(&mut out, 0);
    push_f64(&mut out, 30.0);
    push_f64(&mut out, 12.0);
    out.extend_from_slice(&[0; 24]);
    out.extend_from_slice(&[1, 1]);
    push_u16(&mut out, 0);
    out.extend_from_slice(&[0; 3 + 7 + 96 + 61]);
    push_u32(&mut out, 3);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_new_class(&mut out, 0, "CSkFont");
    push_mfc_utf16(&mut out, "Arial");
    out.extend_from_slice(&[0; 6 + 58]);
    push_u16(&mut out, 6);
    out.extend_from_slice(&[0; 18]);
    push_u32(&mut out, 0);

    let mut cur = Cursor::new(&out);
    let decoded = SkpCodec
        .decode(&mut cur, &DecodeOptions::default())
        .expect("v3 camera decode succeeds");
    assert!(decoded.report().losses.iter().all(|l| {
        !SkpLossCode::ModelStreamUnreadable.matches(l) && !SkpLossCode::CameraInvalid.matches(l)
    }));
    let views: Vec<_> = decoded
        .ir()
        .model
        .drawings
        .iter()
        .filter_map(|d| match &d.definition {
            DrawingDefinition::View(v) => Some((d.name.as_deref(), v.as_ref())),
            _ => None,
        })
        .collect();
    assert_eq!(views.len(), 2);
    let model_view = views
        .iter()
        .find(|(n, _)| n.is_none())
        .expect("model cam")
        .1;
    let m_orig = model_view.origin.expect("origin").get();
    assert!((m_orig.x - 254.0).abs() < 1e-9);
    assert!((m_orig.y - 21.0 * 25.4).abs() < 1e-9);
    assert!((m_orig.z - 30.0 * 25.4).abs() < 1e-9);
    let m_dir_v = model_view.direction.expect("dir");
    let m_dir = m_dir_v.as_raw();
    assert!((m_dir[0]).abs() < 1e-9);
    assert!((m_dir[1] + 1.0).abs() < 1e-9);
    assert!((m_dir[2]).abs() < 1e-9);
    let m_x_v = model_view.x_direction.expect("x_dir");
    let m_x = m_x_v.as_raw();
    assert!((m_x[0] - 1.0).abs() < 1e-9);
    assert!((m_x[1]).abs() < 1e-9);
    assert!((m_x[2]).abs() < 1e-9);
    let scene_view = views
        .iter()
        .find(|(n, _)| *n == Some("LookScene"))
        .expect("scene cam")
        .1;
    let s_orig = scene_view.origin.expect("origin").get();
    assert!((s_orig.x - 2.0 * 25.4).abs() < 1e-9);
    assert!((s_orig.y - 2.0 * 25.4).abs() < 1e-9);
    assert!((s_orig.z - 3.0 * 25.4).abs() < 1e-9);
    let s_dir_v = scene_view.direction.expect("dir");
    let s_dir = s_dir_v.as_raw();
    assert!((s_dir[0] + 1.0).abs() < 1e-9);
    assert!((s_dir[1]).abs() < 1e-9);
    assert!((s_dir[2]).abs() < 1e-9);
    let s_x_v = scene_view.x_direction.expect("x_dir");
    let s_x = s_x_v.as_raw();
    assert!((s_x[0]).abs() < 1e-9);
    assert!((s_x[1] + 1.0).abs() < 1e-9);
    assert!((s_x[2]).abs() < 1e-9);
}

#[test]
fn public_decode_root_text_referencing_nested_vertex_adds_no_phantom_body() {
    let mut out = Vec::new();
    push_mfc_utf16(&mut out, "SketchUp Model");
    push_mfc_utf16(&mut out, "{20.0.1}");
    out.extend_from_slice(&[0x39; 16]);
    push_mfc_utf16(&mut out, "nested_ref.skp");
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
    // RO + post_ro + CComponent + CMaterialManager + CLayerManager + root CLayerGroup
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0; 213 + 8]);
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);

    // Track exact slot IDs (next_slot starts at 5 after CVersionMap(1,2) and CCamera(3,4)).
    let mut next_slot = 5_u16;
    push_u32(&mut out, 1); // 1 definition
    push_new_class(&mut out, 1, "CComponentDefinition");
    next_slot += 1;
    let def_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    out.extend_from_slice(&[0; 22]);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 1); // 1 face in definition
    push_new_class(&mut out, 3, "CFace");
    next_slot += 2;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    for c in [0.0, 0.0, 1.0, 0.0] {
        push_f64(&mut out, c);
    }
    push_u32(&mut out, 1);
    push_new_class(&mut out, 1, "CLoop");
    next_slot += 1;
    let loop_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 0]);
    push_new_class(&mut out, 1, "CEdgeUse");
    let eu_cls = next_slot;
    next_slot += 2;
    push_preamble(&mut out, true);
    push_new_class(&mut out, 2, "CEdge");
    let e_cls = next_slot;
    next_slot += 2;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_new_class(&mut out, 0, "CVertex");
    let v_cls = next_slot;
    next_slot += 1;
    let v0_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_class_ref(&mut out, v_cls);
    let v1_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    push_vec3(&mut out, [8.0, 0.0, 0.0]);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);
    push_class_ref(&mut out, eu_cls);
    next_slot += 1;
    push_preamble(&mut out, true);
    push_class_ref(&mut out, e_cls);
    next_slot += 1;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_u16(&mut out, v1_obj);
    push_class_ref(&mut out, v_cls);
    let v2_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    push_vec3(&mut out, [0.0, 8.0, 0.0]);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);
    push_class_ref(&mut out, eu_cls);
    next_slot += 1;
    push_preamble(&mut out, true);
    push_class_ref(&mut out, e_cls);
    next_slot += 1;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_u16(&mut out, v2_obj);
    push_u16(&mut out, v0_obj);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_u16(&mut out, loop_obj);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u32(&mut out, 0); // rels
    push_u16(&mut out, 0); // active_section
    out.extend_from_slice(&[0x51; 16]);
    push_mfc_utf16(&mut out, "TriDef");
    push_mfc_utf16(&mut out, "");
    push_mfc_utf16(&mut out, "");
    push_u32(&mut out, 0);
    out.extend_from_slice(&[0; 39]);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);

    // Root entities: 1 CComponentInstance + 1 CText referencing v0_obj inside the instance.
    push_u32(&mut out, 2);
    push_new_class(&mut out, 1, "CComponentInstance");
    next_slot += 1;
    let inst_obj = next_slot;
    next_slot += 1;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_u16(&mut out, def_obj);
    for v in [
        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 0.0, 0.0, 1.0,
    ] {
        push_f64(&mut out, v);
    }
    push_mfc_utf16(&mut out, "TriInst");
    out.extend_from_slice(&[0x52; 16]);

    push_new_class(&mut out, 1, "CText");
    next_slot += 2;
    push_preamble(&mut out, true);
    push_draw_base_v5(&mut out, 0, 0);
    push_new_class(&mut out, 1, "CSkFont");
    next_slot += 1;
    let font_obj = next_slot;
    push_preamble(&mut out, true);
    push_mfc_utf16(&mut out, "Arial");
    push_u16(&mut out, 0);
    push_u32(&mut out, 12);
    push_u8(&mut out, 0);
    push_f64(&mut out, 10.0);
    push_f64(&mut out, 0.0);
    push_f64(&mut out, 0.0);
    push_u32(&mut out, 2);
    push_u32(&mut out, 4);
    push_vec3(&mut out, [0.0, 0.0, 0.0]);
    push_u16(&mut out, v0_obj);
    push_u16(&mut out, 0);
    push_u32(&mut out, 1);
    push_u16(&mut out, inst_obj);
    push_u32(&mut out, 0);
    let mut ttail = [0_u8; 63];
    ttail[0..8].copy_from_slice(&1.0_f64.to_le_bytes());
    ttail[48..52].copy_from_slice(&2_u32.to_le_bytes());
    ttail[62] = 1;
    out.extend_from_slice(&ttail);
    push_mfc_utf16(&mut out, "CornerNote");
    out.extend_from_slice(&[0; 5]);

    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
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
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_preamble(&mut out, true);
    out.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        push_vec3(&mut out, [0.0, 0.0, 0.0]);
    }
    out.extend_from_slice(&[0; 68]);
    push_preamble(&mut out, true);
    push_u16(&mut out, font_obj);
    out.extend_from_slice(&[0; 58]);
    push_preamble(&mut out, true);
    push_u16(&mut out, font_obj);
    out.extend_from_slice(&[0; 22]);
    push_u16(&mut out, font_obj);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u16(&mut out, 0);
    push_u16(&mut out, 0);
    push_u8(&mut out, 0);
    push_preamble(&mut out, true);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u8(&mut out, 1);
    push_u32(&mut out, 0);
    push_u32(&mut out, 1);

    let mut cur = Cursor::new(&out);
    let decoded = SkpCodec
        .decode(&mut cur, &DecodeOptions::default())
        .expect("public decode succeeds");
    assert!(
        !decoded
            .report()
            .losses
            .iter()
            .any(|l| SkpLossCode::ModelStreamUnreadable.matches(l)),
        "unexpected stop loss: {:?}",
        decoded.report().losses
    );
    assert_eq!(
        decoded.ir().geometry.bodies.len(),
        1,
        "must not emit phantom FreeVertex body in root"
    );
    assert_eq!(
        decoded.ir().geometry.vertices.len(),
        3,
        "must reuse component definition vertex instead of duplicating it into root"
    );
}
