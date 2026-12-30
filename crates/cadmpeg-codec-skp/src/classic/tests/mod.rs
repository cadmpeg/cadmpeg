// SPDX-License-Identifier: Apache-2.0
//! Unit tests and synthetic builders for the classic MFC binary `SketchUp` reader.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

mod entities;
mod public_decode;

use super::{
    parse_header, read_model, scan_structure, ClassicHeader, CDIB_MARKER, VERSION_MAP_MARKER,
    VERSION_MAP_TERMINATOR,
};
use crate::container::{parse_preamble, PreambleOutcome};
use crate::test_support::{minimal_png, push_mfc_utf16};
use crate::SkpCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

pub(super) fn push_u8(out: &mut Vec<u8>, v: u8) {
    out.push(v);
}

pub(super) fn push_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(super) fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(super) fn push_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(super) fn push_f64(out: &mut Vec<u8>, v: f64) {
    out.extend_from_slice(&v.to_le_bytes());
}

pub(super) fn push_vec3(out: &mut Vec<u8>, v: [f64; 3]) {
    for c in v {
        push_f64(out, c);
    }
}

pub(super) fn push_new_class(out: &mut Vec<u8>, schema: u16, name: &str) {
    push_u16(out, 0xFFFF);
    push_u16(out, schema);
    let len = u16::try_from(name.len()).expect("class name fits u16");
    push_u16(out, len);
    out.extend_from_slice(name.as_bytes());
}

pub(super) fn push_class_ref(out: &mut Vec<u8>, class_slot: u16) {
    push_u16(out, 0x8000 | class_slot);
}

pub(super) fn push_preamble(out: &mut Vec<u8>, has_pid: bool) {
    push_u16(out, 0); // null CAttributeContainer
    if has_pid {
        push_u8(out, 0); // pid bitmask = 0
    }
}

pub(super) fn push_draw_base_v5(out: &mut Vec<u8>, mat_slot: u16, layer_slot: u16) {
    push_u16(out, mat_slot);
    push_u8(out, 0); // hidden
    push_u8(out, 1); // casts_shadows
    push_u8(out, 1); // receives_shadows
    push_u8(out, 0); // soft
    push_u8(out, 0); // smooth
    push_u8(out, 0); // reserved
    push_u16(out, layer_slot);
}

pub(crate) fn build_synthetic_v20_triangle(trailing: &[u8], truncate_at: Option<usize>) -> Vec<u8> {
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
    out.extend_from_slice(&[0; 4]);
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

pub(super) fn decode_classic_fixture(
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
    let model = read_model(&ctx, root, &header, &preamble.version, &mut losses).unwrap();
    (model, losses)
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "test fixture toggles for optional synthetic classic sections"
)]
#[derive(Default)]
pub(super) struct CustomV20Opts {
    pub(super) major: u32,
    pub(super) extra_mats: Vec<(String, [u8; 4], f64, bool)>,
    pub(super) extra_root_entities: Vec<u8>,
    pub(super) extra_root_count: u32,
    pub(super) ftc_on_face: bool,
    pub(super) with_ellipse_arc: bool,
    pub(super) with_dim_and_text: bool,
    pub(super) with_radial_dim: bool,
    pub(super) v4_draw_flags: bool,
}

pub(super) fn push_draw_base_v4(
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

pub(super) fn build_custom_classic(opts: &CustomV20Opts) -> Vec<u8> {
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
    if major >= 17 {
        out.extend_from_slice(&[0; 4]);
    } else if major >= 4 {
        out.extend_from_slice(&[0; 3]);
    } else {
        out.push(0);
    }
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
                [1.0, 2.0, 3.0, 4.0],
                [5.0, 6.0, 7.0, 8.0],
                [9.0, 10.0, 11.0, 12.0],
                [13.0, 14.0, 15.0, 16.0],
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
        push_vec3(&mut out, [0.0, -6.0, 0.0]);
        push_f64(&mut out, 0.0);
        push_f64(&mut out, std::f64::consts::PI);
        push_vec3(&mut out, [0.0, 0.0, 4.0]);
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
        push_f64(&mut out, 1.25);
        push_f64(&mut out, -12.5);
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
fn scan_structure_rejects_inverted_version_map_offset() {
    let bytes = [0_u8; 8];
    let root = cadmpeg_core::decode::View::over_retained(&bytes);
    let header = ClassicHeader {
        model_guid: [0; 16],
        saved_path: String::new(),
        saved_timestamp: 0,
        version_map_offset: 6,
        version_map_entries_offset: 2,
    };
    let scan = scan_structure(root, &header);
    assert!(!scan.version_map.terminated);
    assert_eq!(scan.version_map.byte_len, 0);
    assert_eq!(scan.model_offset, 2);
}
