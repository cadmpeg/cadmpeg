// SPDX-License-Identifier: Apache-2.0
//! Unit tests for appearance precedence, material channels, transparency
//! polarity, face/mesh sub-segment colours, occurrence overrides, textures,
//! HSF 18.00 image headers, shell UV decoding, and display states.

use std::io::Cursor;

use cadmpeg_ir::appearance::{AppearancePrecedence, AppearanceTarget, TextureAssetId};
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::configuration::ArrangementKind;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::tessellation::ColorAddressing;
use cadmpeg_ir::validate::validate_neutral;
use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

use super::materials_xml::XmlMaterial;
use super::{
    apply_material_record, parse_shell_uvs, resolve_appearance, LayerInputs, SegmentAppearance,
};
use crate::dialect::Grammar;
use crate::hsf::walk::{Material, MaterialValue};
use crate::test_support::hsf::{box_shells, Item, Stream};
use crate::test_support::{emodel_with, part_package, zlib_stored};
use crate::EdrawingsCodec;

fn decode_bytes(bytes: &[u8]) -> CadIr {
    EdrawingsCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds")
        .ir()
        .clone()
}

fn assert_near(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 1.0e-3,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn precedence_orders_display_state_then_node_then_sub_then_body_then_xml() {
    let body_xml = XmlMaterial {
        color1: Some([1.0, 0.0, 0.0]),
        color2: Some([0.2, 0.3, 0.4]),
        ..XmlMaterial::default()
    };
    let mut body = SegmentAppearance::default();
    let mut sub = SegmentAppearance::default();
    let mut node = SegmentAppearance::default();

    let res = resolve_appearance(
        LayerInputs {
            body_xml: Some(&body_xml),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    let c = res.base_color.expect("xml color");
    assert_near(c.r(), 0.2);
    assert_near(c.g(), 0.3);
    assert_near(c.b(), 0.4);
    assert_near(c.a(), 1.0);

    body.face_colour = Some([0.1, 0.8, 0.2]);
    let res = resolve_appearance(
        LayerInputs {
            body: Some(&body),
            body_xml: Some(&body_xml),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    assert_near(res.base_color.unwrap().g(), 0.8);

    sub.face_colour = Some([0.9, 0.1, 0.1]);
    let res = resolve_appearance(
        LayerInputs {
            sub: Some(&sub),
            body: Some(&body),
            body_xml: Some(&body_xml),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    assert_near(res.base_color.unwrap().r(), 0.9);

    node.face_colour = Some([0.0, 0.0, 0.75]);
    node.face_colour_locked = true;
    node.default_transmission = Some(0.75);
    let res = resolve_appearance(
        LayerInputs {
            node: Some(&node),
            sub: Some(&sub),
            body: Some(&body),
            body_xml: Some(&body_xml),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    let c = res.base_color.unwrap();
    assert_near(c.b(), 0.75);
    assert_near(c.a(), 0.25);
    assert!(res.locked);

    let res = resolve_appearance(
        LayerInputs {
            display_state: Some((Some([1.0, 1.0, 0.0]), Some(0.0))),
            node: Some(&node),
            sub: Some(&sub),
            body: Some(&body),
            body_xml: Some(&body_xml),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    let c = res.base_color.unwrap();
    assert_near(c.r(), 1.0);
    assert_near(c.g(), 1.0);
    assert_near(c.b(), 0.0);
    assert_near(c.a(), 1.0);
}

#[test]
fn material_channels_extract_specular_mirror_transmission_emission_gloss_and_index() {
    let mut seg = SegmentAppearance::default();
    let mat = Material {
        mask: 0x1,
        diffuse: Some(MaterialValue::Rgb([200, 100, 50])),
        specular: Some(MaterialValue::Rgb([127, 128, 255])),
        mirror: Some(MaterialValue::Rgb([64, 32, 16])),
        transmission: Some(MaterialValue::Rgb([191, 191, 191])),
        emission: Some(MaterialValue::Rgb([10, 20, 30])),
        gloss: Some(12.5),
        index: Some(1.5),
    };
    apply_material_record(&mat, &mut seg);
    let res = resolve_appearance(
        LayerInputs {
            body: Some(&seg),
            ..LayerInputs::default()
        },
        Vec::new(),
    );
    let c = res.base_color.expect("diffuse color");
    assert_near(c.r(), 200.0 / 255.0);
    assert_near(c.a(), 1.0 - 191.0 / 255.0);
    let prop = |name: &str| {
        res.properties
            .iter()
            .find(|(k, _)| k.as_str() == name)
            .map(|(_, v)| v.get())
    };
    assert_near(prop("specular.r").unwrap(), 127.0 / 255.0);
    assert_near(prop("mirror.b").unwrap(), 16.0 / 255.0);
    assert_near(prop("emission.g").unwrap(), 20.0 / 255.0);
    assert_near(prop("gloss").unwrap(), 12.5);
    assert_near(prop("index_of_refraction").unwrap(), 1.5);
}

#[test]
fn shell_uv_attributes_dequantize_opcode_3_and_read_opcode_27() {
    let mut attrs = vec![3, 1, 2];
    for f in [0.0_f32, 0.25, 1.0, 0.75] {
        attrs.extend_from_slice(&f.to_le_bytes());
    }
    attrs.push(8);
    attrs.extend_from_slice(&4_u32.to_le_bytes());
    // MSB-first LE u32 word: (0, 0) in high 16 bits, (255, 255) in low 16 bits.
    attrs.extend_from_slice(&0x0000_ffff_u32.to_le_bytes());
    attrs.push(0);
    let uvs = parse_shell_uvs(&attrs, 2, (19, 10)).expect("opcode 3 uvs");
    assert_eq!(uvs.len(), 2);
    assert_near(uvs[0][0], 0.0);
    assert_near(uvs[0][1], 0.25);
    assert_near(uvs[1][0], 1.0);
    assert_near(uvs[1][1], 0.75);

    let mut raw = vec![27, 2];
    for f in [0.1_f32, 0.2, 0.8, 0.9] {
        raw.extend_from_slice(&f.to_le_bytes());
    }
    raw.push(0);
    let uvs = parse_shell_uvs(&raw, 2, (19, 10)).expect("opcode 27 uvs");
    assert_near(uvs[0][0], 0.1);
    assert_near(uvs[1][1], 0.9);
}

#[test]
fn shell_uv_opcode_3_uses_shared_byte_packing_rule() {
    // width=2, bits=8, odd vertex count=3: packed MSB-first in two LE u32 words (8 bytes).
    let mut w2 = vec![3, 1, 2];
    for f in [0.0_f32, 0.0, 255.0, 255.0] {
        w2.extend_from_slice(&f.to_le_bytes());
    }
    w2.push(8);
    w2.extend_from_slice(&8_u32.to_le_bytes());
    w2.extend_from_slice(&0x1122_3344_u32.to_le_bytes());
    w2.extend_from_slice(&0x5566_0000_u32.to_le_bytes());
    w2.push(0);
    let uvs2 = parse_shell_uvs(&w2, 3, (19, 10)).expect("width 2 word-packed uvs");
    assert_eq!(uvs2.len(), 3);
    assert_near(uvs2[0][0], f64::from(0x11_u8));
    assert_near(uvs2[0][1], f64::from(0x22_u8));
    assert_near(uvs2[1][0], f64::from(0x33_u8));
    assert_near(uvs2[1][1], f64::from(0x44_u8));
    assert_near(uvs2[2][0], f64::from(0x55_u8));
    assert_near(uvs2[2][1], f64::from(0x66_u8));

    // width=3, bits=8, vertex count=2: sequential byte packing (6 bytes).
    let mut w3 = vec![3, 1, 3];
    for f in [0.0_f32, 0.0, 0.0, 255.0, 255.0, 255.0] {
        w3.extend_from_slice(&f.to_le_bytes());
    }
    w3.push(8);
    w3.extend_from_slice(&6_u32.to_le_bytes());
    w3.extend_from_slice(&[0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
    w3.push(0);
    let uvs3 = parse_shell_uvs(&w3, 2, (19, 10)).expect("width 3 byte-packed uvs");
    assert_eq!(uvs3.len(), 2);
    assert_near(uvs3[0][0], f64::from(0x11_u8));
    assert_near(uvs3[0][1], f64::from(0x22_u8));
    assert_near(uvs3[1][0], f64::from(0x44_u8));
    assert_near(uvs3[1][1], f64::from(0x55_u8));
}

#[test]
fn materials_xml_fallback_and_hsf_18_image_texture_round_trip() {
    let jpeg: &[u8] = &[
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, 0x00, 0xff, 0xd9,
    ];
    let mut s = Stream::of(Grammar::new(18, 0));
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    s.open("../texturedefs").v_texture("tex").slot().close();
    s.style("../texturedefs");
    s.texture_matrix();
    s.material("diffuse color=(r=1.0 g=1.0 b=1.0),diffuse texture=(tex)");
    s.open("body0sub0");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close().close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    let uv_tail = {
        let mut t = vec![3, 1, 2];
        for f in [0.0_f32, 0.0, 1.0, 1.0] {
            t.extend_from_slice(&f.to_le_bytes());
        }
        t.push(8);
        t.extend_from_slice(&8_u32.to_le_bytes());
        t.extend_from_slice(&[0, 0, 255, 0, 255, 255, 0, 255]);
        t
    };
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        let id = u32::try_from(idx + 1).unwrap();
        s.shell_with_tail(id, &points, &strips, &uv_tail);
    }
    s.separator();
    s.side_image(0, jpeg).close();
    s.separator().trailer_and_end();

    let model = emodel_with("18.00", &[], &zlib_stored(&s.into_bytes()), &[]);
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<Materials MaterialsVersion="1.0" RealViewEnabled="false">
  <Entity name="shared/body0">
    <Material>
      <MaterialProps Transparency="0" Emission="0" Ambient="0.5" Diffuse="1" Specular="0.5" Shininess="0.4"/>
      <RVAppearanceProps MaterialName="polishedwood" TextureMappingMode="41" FaceWidth="0" ColorForm="1" Reflectivity="0.2" ColorMix="0" SurfaceFinishShaderType="0" BumpTextureFilename="" BumpStrength="0.001" DisplacementDistance="0.001" CustomBumpIsNormalMap="true" CustomBumpIsStencilMap="false">
        <MaterialColor1 red="100" green="100" blue="100"/>
        <MaterialColor2 red="128" green="64" blue="32"/>
      </RVAppearanceProps>
    </Material>
  </Entity>
</Materials>"#;
    let pkg = archive(&[
        RawEntry::stored("eModel", &model),
        RawEntry::stored("materials.xml", xml.as_bytes()),
    ]);
    let ir = decode_bytes(&pkg);
    assert_eq!(ir.model.assets.len(), 1);
    let AssetContent::Embedded { data } = &ir.model.assets[0].content else {
        panic!("expected embedded JPEG asset");
    };
    assert_eq!(data.as_bytes(), jpeg);
    assert_eq!(
        ir.model.assets[0]
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("image/jpeg")
    );
    let body_app = ir
        .model
        .appearances
        .iter()
        .find(|a| !a.textures.is_empty())
        .expect("appearance with texture");
    assert_eq!(
        body_app.textures[0].asset_guid,
        TextureAssetId::Asset(ir.model.assets[0].id.clone())
    );
    assert_near(body_app.textures[0].mapping.u_scale.unwrap().get(), 0.5);
    assert_near(body_app.textures[0].mapping.v_scale.unwrap().get(), -0.5);
    assert_eq!(ir.model.tessellations.len(), 1);
    assert_eq!(ir.model.tessellations[0].texture_coordinates().len(), 1);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn assembly_sub_colours_locked_occurrence_override_and_display_states_validate() {
    let mut s = Stream::new();
    s.header(3).camera("default");
    s.open("config0");
    s.open("displaystates");
    s.user_option("current=disp0");
    s.open("disp0");
    s.open("comp0")
        .user_option(
            "path=config0/sheet0/view0/3dmodel/includes/assempart0,vis=on,color=0 0 1,transmission=0",
        )
        .close();
    s.close();
    s.open("disp1");
    s.open("comp0")
        .user_option(
            "path=config0/sheet0/view0/3dmodel/includes/assempart1,vis=on,color=1 0 0,transmission=0.5",
        )
        .close();
    s.close().close();
    s.open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("assempart0");
    s.user_option("name=PartA,defaultcolor=0 0 1,defaulttransmission=0");
    s.colour([0, 0, 255]);
    s.raw(b"R");
    s.raw(&0x10_0000_u32.to_le_bytes());
    s.raw(&0x10_0000_u32.to_le_bytes());
    s.raw(&4_u32.to_le_bytes());
    s.raw(&4_u32.to_le_bytes());
    s.raw(&1_u32.to_le_bytes());
    s.raw(&1_u32.to_le_bytes());
    s.raw(&0_u32.to_le_bytes());
    s.open("part");
    s.open("/include library/shared/body0");
    s.colour([200, 200, 200]);
    s.open("body0sub0").colour([255, 0, 0]);
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.open("body0sub1").colour([0, 255, 0]);
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close().close();
    s.include("/include library/shared/body0");
    s.close().close();
    s.open("assempart1").user_option("name=PartB").open("part");
    s.include("/include library/shared/body0");
    s.close().close();
    s.close().close().close().close().close();
    s.separator();
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        s.shell(u32::try_from(idx).unwrap(), &points, &strips);
    }
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.model.occurrences.len(), 2);
    let occ_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(b.target.entity, AppearanceTarget::Occurrence(_)))
        .expect("occurrence binding");
    assert_eq!(occ_binding.precedence, Some(AppearancePrecedence::Outer));
    let face_bindings = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|b| matches!(b.target.entity, AppearanceTarget::Face(_)))
        .count();
    let mesh_colours = ir.model.tessellations.iter().any(|t| {
        t.colors()
            .is_some_and(|c| c.addressing == ColorAddressing::Triangle)
    });
    assert!(face_bindings >= 3 || mesh_colours);
    assert_eq!(ir.design.arrangements.len(), 2);
    let disp1 = ir
        .design
        .arrangements
        .iter()
        .find(|a| {
            a.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("disp1")
        })
        .expect("disp1 arrangement");
    assert_eq!(disp1.kind, Some(ArrangementKind::Display));
    assert_eq!(disp1.appearances.len(), 1);
    assert_near(disp1.appearances[0].transparency.unwrap().get(), 0.5);
    let report = validate_neutral(&ir).expect("validate");
    assert!(
        report
            .findings
            .iter()
            .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
        "{:?}",
        report.findings
    );
}

#[test]
fn texture_and_style_matching_requires_exact_names_and_whole_components() {
    use super::{find_image_for_texture, resolve_style_segment, Emitter, StyleMatch, TreeIndex};
    use crate::hsf::tree::{SegmentId, SegmentTree};
    use cadmpeg_core::decode::View;

    let mut s = Stream::new();
    s.open("config0").open("my_texturedefs").close();
    s.open("part0").open("body0").close().close().close();
    s.open("include library")
        .open("shared")
        .open("texturedefs")
        .close()
        .close()
        .close();
    s.raw(b"z");
    let bytes = s.into_bytes();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree =
        SegmentTree::collect(&ctx, View::over_retained(&bytes), Grammar::new(19, 10)).unwrap();
    assert!(tree.stop.is_none());
    let find_seg = |name: &str| {
        (0..tree.segments.len())
            .map(SegmentId)
            .find(|&id| tree.segments[id.0].name == name)
            .unwrap()
    };
    let body0 = find_seg("body0");
    let texdefs = find_seg("texturedefs");
    let mut seg_app: std::collections::HashMap<SegmentId, SegmentAppearance> =
        std::collections::HashMap::new();
    seg_app
        .entry(body0)
        .or_default()
        .texture_defs
        .push(("texture10".to_owned(), "img10".to_owned()));
    seg_app
        .entry(body0)
        .or_default()
        .style_refs
        .push("../texturedefs".to_owned());
    seg_app
        .entry(texdefs)
        .or_default()
        .texture_defs
        .push(("tex".to_owned(), "img_tex".to_owned()));
    let incl = find_seg("include library");
    let shared = find_seg("shared");
    let mut style_by_child = std::collections::HashMap::new();
    style_by_child.insert((tree.root(), "include library"), StyleMatch::Unique(incl));
    style_by_child.insert((incl, "shared"), StyleMatch::Unique(shared));
    style_by_child.insert((shared, "texturedefs"), StyleMatch::Unique(texdefs));
    let images = vec![super::ParsedImage {
        offset: 1,
        name: "img_tex".to_owned(),
        compression: 2,
        data: b"x",
        alpha: None,
        reopened_id: None,
    }];
    let mut global_images = std::collections::BTreeMap::new();
    global_images.insert("img_tex".to_owned(), (0, false));
    let index = TreeIndex {
        tree: &tree,
        seg_app,
        body_segments: Vec::new(),
        body_subs: Vec::new(),
        images,
        seg_images: std::collections::BTreeMap::new(),
        global_images,
        style_by_child,
    };
    let mut emitter = Emitter {
        appearance_cache: std::collections::BTreeMap::new(),
        asset_cache: std::collections::BTreeMap::new(),
        style_cache: std::collections::HashMap::new(),
        texture_notes: std::collections::BTreeMap::new(),
        next_binding: 0,
        next_asset: 0,
    };
    assert_eq!(
        find_image_for_texture(&index, body0, None, "0", &mut emitter),
        None
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "../texturedefs"),
        StyleMatch::None
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "/include library/shared/texturedefs"),
        StyleMatch::Unique(texdefs)
    );
    let mut index = index;
    index.seg_app.get_mut(&body0).unwrap().style_refs =
        vec!["/include library/shared/texturedefs".to_owned()];
    assert_eq!(
        find_image_for_texture(&index, body0, None, "tex", &mut emitter),
        Some(0)
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "texturedefs"),
        StyleMatch::None
    );
}

#[test]
fn transparency_only_override_uses_body_colour_and_compares_all_bodies() {
    let mut s = Stream::new();
    s.header(3).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    // Multi-body occurrence matching body0's red colour but differing from body1's blue.
    s.open("assempart0").user_option("defaultcolor=1 0 0");
    s.open("part");
    s.open("/include library/shared/body0").colour([255, 0, 0]);
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.open("/include library/shared/body1").colour([0, 0, 255]);
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.include("/include library/shared/body1");
    s.close().close();
    // Single-body occurrence overriding only transparency.
    s.open("assempart1").user_option("defaulttransmission=0.5");
    s.open("part");
    s.include("/include library/shared/body0");
    s.close().close();
    s.close().close().close().close().close();
    s.separator();
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        s.shell(u32::try_from(idx).unwrap(), &points, &strips);
    }
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        s.shell(u32::try_from(idx + 6).unwrap(), &points, &strips);
    }
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert_eq!(ir.model.occurrences.len(), 2);
    let occ0 = &ir.model.occurrences[0];
    let occ1 = &ir.model.occurrences[1];
    let binding0 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Occurrence(occ0.id.clone()))
        .expect("multi-body override binding is kept because body1 differs");
    let app0 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == binding0.appearance)
        .unwrap();
    assert_near(app0.base_color.unwrap().r(), 1.0);
    assert_near(app0.base_color.unwrap().b(), 0.0);

    let binding1 = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Occurrence(occ1.id.clone()))
        .expect("transparency-only override keeps body colour and applies opacity");
    let app1 = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == binding1.appearance)
        .unwrap();
    let c1 = app1.base_color.expect("inherited body colour");
    assert_near(c1.r(), 1.0);
    assert_near(c1.g(), 0.0);
    assert_near(c1.b(), 0.0);
    assert_near(c1.a(), 0.5);
}

#[test]
fn unreadable_materials_xml_reports_materials_unreadable_code() {
    let mut s = Stream::new();
    s.header(3).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close();
    s.separator();
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        s.shell(u32::try_from(idx).unwrap(), &points, &strips);
    }
    s.separator().trailer_and_end();

    let model = emodel_with("19.10", &[], &zlib_stored(&s.into_bytes()), &[]);
    let pkg = archive(&[
        RawEntry::stored("eModel", &model),
        RawEntry::stored("materials.xml", b"<Materials><unclosed>"),
    ]);
    let decoded = EdrawingsCodec
        .decode(&mut Cursor::new(&pkg), &DecodeOptions::default())
        .expect("decode succeeds despite unreadable materials.xml");
    let codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    assert!(codes.contains(&crate::loss::EdrawingsLossCode::AppearanceMaterialsUnreadable.kind()));
    assert!(!codes.contains(&crate::loss::EdrawingsLossCode::AppearanceTextureReduced.kind()));
}

fn decode_with_report(bytes: &[u8]) -> (CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let decoded = EdrawingsCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode succeeds");
    (decoded.ir().clone(), decoded.report().losses.clone())
}

fn pstr(s: &mut Stream, text: &str) {
    s.raw(&[u8::try_from(text.len()).unwrap()]);
    s.raw(text.as_bytes());
}

fn image_record(s: &mut Stream, name: &str, bytes: &[u8]) {
    s.raw(b"i");
    s.raw(&[0; 12]);
    s.raw(&163_u32.to_le_bytes());
    pstr(s, name);
    s.raw(&[2, 0, 0, 0, 2, 0, 0, 0, 2]);
    s.raw(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    s.raw(bytes);
    s.raw(&[0x00, 0xff]);
}

fn texture_def(s: &mut Stream, tex_name: &str, img_name: &str) {
    s.raw(&[b'V', 0x40, 0x00, b't']);
    pstr(s, tex_name);
    pstr(s, img_name);
    s.raw(&[0x01, 0xc0, 0x02, 0x00, 0x01, 0x01]);
}

fn sample_jpeg(tag: u8) -> Vec<u8> {
    vec![
        0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00,
        0x01, 0x00, 0x01, 0x00, tag, 0xff, 0xd9,
    ]
}

fn box_uv_tail() -> Vec<u8> {
    let mut t = vec![27, 2];
    for f in [0.0_f32, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0] {
        t.extend_from_slice(&f.to_le_bytes());
    }
    t
}

fn emit_box_shells(s: &mut Stream, start_id: u32, tail: &[u8]) {
    for (idx, item) in box_shells([0.01, 0.01, 0.01]).into_iter().enumerate() {
        let Item::Shell { points, strips } = item else {
            continue;
        };
        s.shell_with_tail(
            start_id + u32::try_from(idx).unwrap(),
            &points,
            &strips,
            tail,
        );
    }
}

#[test]
fn sub_segment_texture_and_material_property_override_body_with_texture() {
    let jpg_a = sample_jpeg(1);
    let jpg_b = sample_jpeg(2);
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    s.colour([200, 200, 200]);
    texture_def(&mut s, "tex_a", "img_a");
    texture_def(&mut s, "tex_b", "img_b");
    image_record(&mut s, "img_a", &jpg_a);
    image_record(&mut s, "img_b", &jpg_b);
    s.material("diffuse texture=(tex_a)");
    // Sub 0 keeps the same base colour but overrides texture to tex_b.
    s.open("body0sub0");
    s.colour([200, 200, 200]);
    texture_def(&mut s, "tex_b", "img_b");
    s.material("diffuse texture=(tex_b)");
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close();
    // Sub 1 keeps the same base colour and texture but adds a distinct gloss value.
    s.open("body0sub1");
    s.colour([200, 200, 200]);
    s.raw(&[b'"', 1, 0x20]);
    s.raw(&42.0_f32.to_le_bytes());
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close().close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert_eq!(ir.model.assets.len(), 2);
    let face_bindings: Vec<_> = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|b| matches!(b.target.entity, AppearanceTarget::Face(_)))
        .collect();
    assert!(
        face_bindings.len() >= 6,
        "expected face bindings for both tex_b and gloss sub-segments, got {}",
        face_bindings.len()
    );
    let has_gloss_binding = face_bindings.iter().any(|b| {
        ir.model
            .appearances
            .iter()
            .find(|a| a.id == b.appearance)
            .is_some_and(|a| a.properties.iter().any(|(k, _)| k.as_str() == "gloss"))
    });
    assert!(has_gloss_binding, "sub1 gloss face binding missing");
    let has_tex_b_binding = face_bindings.iter().any(|b| {
        ir.model
            .appearances
            .iter()
            .find(|a| a.id == b.appearance)
            .is_some_and(|a| {
                a.textures
                    .iter()
                    .any(|t| t.paths.iter().any(|p| p == "tex_b"))
            })
    });
    assert!(has_tex_b_binding, "sub0 tex_b face binding missing");
}

#[test]
fn display_state_overrides_do_not_collide_on_duplicate_leaf_names() {
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0");
    s.open("displaystates");
    s.user_option("current=disp0");
    s.open("disp0");
    s.open("comp0")
        .user_option("path=subassem0/assempart0,vis=on,color=0 1 0")
        .close();
    s.close();
    s.open("disp1");
    s.open("comp0")
        .user_option("path=subassem1/assempart0,vis=on,color=1 1 0")
        .close();
    s.close().close();
    s.open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("subassem0").open("assempart0").open("part");
    s.open("/include library/shared/body0").colour([255, 0, 0]);
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close();
    s.open("subassem1").open("assempart0").open("part");
    s.open("/include library/shared/body1").colour([0, 0, 255]);
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body1");
    s.close().close().close();
    s.close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &[]);
    emit_box_shells(&mut s, 6, &[]);
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    let occ_sub0_part = &ir.model.occurrences[1];
    let occ_sub1_part = &ir.model.occurrences[3];
    let sub1_green = ir.model.appearance_bindings.iter().any(|b| {
        b.target.entity == AppearanceTarget::Occurrence(occ_sub1_part.id.clone())
            && ir
                .model
                .appearances
                .iter()
                .find(|a| a.id == b.appearance)
                .and_then(|a| a.base_color)
                .is_some_and(|c| c.g() > 0.9 && c.r() < 0.1)
    });
    assert!(!sub1_green, "disp0 green leaked onto subassem1/assempart0");
    let sub0_green = ir.model.appearance_bindings.iter().any(|b| {
        b.target.entity == AppearanceTarget::Occurrence(occ_sub0_part.id.clone())
            && ir
                .model
                .appearances
                .iter()
                .find(|a| a.id == b.appearance)
                .and_then(|a| a.base_color)
                .is_some_and(|c| c.g() > 0.9 && c.r() < 0.1)
    });
    assert!(sub0_green, "disp0 green missing on subassem0/assempart0");
    let disp1 = ir
        .design
        .arrangements
        .iter()
        .find(|a| {
            a.name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("disp1")
        })
        .expect("disp1");
    assert_eq!(disp1.appearances.len(), 1);
    let last_step = disp1.appearances[0].path.0.last().unwrap();
    assert_eq!(
        last_step.occurrence,
        cadmpeg_ir::design::selection::StepRef::Occurrence(occ_sub1_part.id.clone())
    );
}

#[test]
fn empty_image_payload_reports_texture_reduced_without_failing() {
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    texture_def(&mut s, "empty_tex", "empty_img");
    image_record(&mut s, "empty_img", &[]);
    s.material("diffuse texture=(empty_tex)");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    s.separator().trailer_and_end();

    let (ir, losses) = decode_with_report(&part_package(&s.into_bytes()));
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert!(ir.model.assets.is_empty());
    assert!(losses
        .iter()
        .any(|l| l.code == crate::loss::EdrawingsLossCode::AppearanceTextureReduced.kind()));
}

#[test]
fn same_name_distinct_images_resolve_per_scope_and_global_conflict_reports_loss() {
    let jpg_a = sample_jpeg(10);
    let jpg_b = sample_jpeg(20);
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("assempart0").open("part");
    s.open("/include library/shared/body0");
    texture_def(&mut s, "tex0", "myimg");
    image_record(&mut s, "myimg", &jpg_a);
    s.material("diffuse texture=(tex0)");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close();
    s.open("assempart1").open("part");
    s.open("/include library/shared/body1");
    texture_def(&mut s, "tex1", "myimg");
    image_record(&mut s, "myimg", &jpg_b);
    s.material("diffuse texture=(tex1)");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body1");
    s.close().close();
    s.close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    emit_box_shells(&mut s, 6, &box_uv_tail());
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert_eq!(ir.model.assets.len(), 2);

    // Conflicting global reopened images referenced without a local image report a loss.
    let mut s2 = Stream::new();
    s2.header(0).camera("default");
    s2.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s2.open("instance0").open("part");
    s2.open("/include library/shared/body0");
    texture_def(&mut s2, "tex0", "shared_img");
    s2.material("diffuse texture=(tex0)");
    for _ in 0..6 {
        s2.shell_placeholder().slot();
    }
    s2.close();
    s2.include("/include library/shared/body0");
    s2.close().close().close().close().close().close();
    s2.separator();
    emit_box_shells(&mut s2, 0, &box_uv_tail());
    s2.separator();
    s2.raw(b"s");
    s2.raw(&100_u32.to_le_bytes());
    image_record(&mut s2, "shared_img", &jpg_a);
    s2.close();
    s2.raw(b"s");
    s2.raw(&101_u32.to_le_bytes());
    image_record(&mut s2, "shared_img", &jpg_b);
    s2.close();
    s2.separator().trailer_and_end();

    let (_, losses) = decode_with_report(&part_package(&s2.into_bytes()));
    assert!(losses
        .iter()
        .any(|l| l.code == crate::loss::EdrawingsLossCode::AppearanceTextureReduced.kind()));
}

#[test]
fn ambiguous_style_reference_reports_texture_reduced() {
    let jpg = sample_jpeg(7);
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("texturedefs");
    texture_def(&mut s, "t", "img");
    image_record(&mut s, "img", &jpg);
    s.close();
    s.open("texturedefs");
    texture_def(&mut s, "t", "img");
    image_record(&mut s, "img", &jpg);
    s.close();
    s.open("/include library/shared/body0");
    s.style("../texturedefs");
    s.material("diffuse texture=(t)");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    s.separator().trailer_and_end();

    let (ir, losses) = decode_with_report(&part_package(&s.into_bytes()));
    assert!(ir.model.assets.is_empty());
    assert!(losses.iter().any(|l| {
        l.code == crate::loss::EdrawingsLossCode::AppearanceTextureReduced.kind()
            && l.message.contains("matched more than one segment")
    }));
}

#[test]
fn non_diffuse_material_channel_text_reports_texture_reduced() {
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    s.colour([128, 128, 128]);
    // Mask 0x01, channels bits 1..=4 (specular, mirror, transmission, emission).
    s.raw(&[b'"', 1, 0x1e]);
    for name in ["spec_tex", "mir_tex", "tr_tex", "em_tex"] {
        pstr(&mut s, name);
    }
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &[]);
    s.separator().trailer_and_end();

    let (_, losses) = decode_with_report(&part_package(&s.into_bytes()));
    let tex_loss = losses
        .iter()
        .find(|l| l.code == crate::loss::EdrawingsLossCode::AppearanceTextureReduced.kind());
    assert!(
        tex_loss.is_some(),
        "expected texture-reduced loss for non-diffuse channel text, got {losses:?}"
    );
}

#[test]
fn single_instance_multi_body_applies_node_and_display_state_override() {
    for lock in [false, true] {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0");
        s.open("displaystates");
        s.user_option("current=disp0");
        s.open("disp0");
        s.open("comp0")
            .user_option("path=instance0,vis=on,color=0 1 0")
            .close();
        s.close().close();
        s.open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        s.open("instance0").user_option("defaultcolor=1 1 0");
        if lock {
            lock_face_colour_record(&mut s);
        }
        s.open("part");
        s.open("/include library/shared/body0").colour([255, 0, 0]);
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.open("/include library/shared/body1").colour([0, 0, 255]);
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body0");
        s.include("/include library/shared/body1");
        s.close().close().close().close().close().close().close();
        s.separator();
        emit_box_shells(&mut s, 0, &[]);
        emit_box_shells(&mut s, 6, &[]);
        s.separator().trailer_and_end();

        let ir = decode_bytes(&part_package(&s.into_bytes()));
        assert_eq!(ir.geometry.bodies.len(), 2);
        assert!(ir.model.occurrences.is_empty());
        for (i, body) in ir.geometry.bodies.iter().enumerate() {
            let binding = ir
                .model
                .appearance_bindings
                .iter()
                .find(|b| b.target.entity == AppearanceTarget::Body(body.id.clone()))
                .expect("body binding");
            let app = ir
                .model
                .appearances
                .iter()
                .find(|a| a.id == binding.appearance)
                .unwrap();
            let c = app.base_color.unwrap();
            if lock {
                assert_near(c.r(), 0.0);
                assert_near(c.g(), 1.0);
                assert_near(c.b(), 0.0);
            } else if i == 0 {
                assert_near(c.r(), 1.0);
                assert_near(c.g(), 0.0);
                assert_near(c.b(), 0.0);
            } else {
                assert_near(c.r(), 0.0);
                assert_near(c.g(), 0.0);
                assert_near(c.b(), 1.0);
            }
        }
    }
}

#[test]
fn node_only_texture_override_binds_to_occurrence() {
    let jpg = sample_jpeg(33);
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("assempart0");
    texture_def(&mut s, "ntex", "nimg");
    image_record(&mut s, "nimg", &jpg);
    s.material("diffuse texture=(ntex)");
    s.open("part");
    s.open("/include library/shared/body0");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close();
    s.open("assempart1").open("part");
    s.include("/include library/shared/body0");
    s.close().close();
    s.close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert_eq!(ir.model.assets.len(), 1);
    let occ0 = &ir.model.occurrences[0];
    let binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Occurrence(occ0.id.clone()));
    assert!(binding.is_some(), "node-only texture override was dropped");
}

#[test]
fn shell_uv_skips_extended_entity_attrs_and_prefers_27_over_28() {
    let mut attrs = vec![99, b'U', 0xff, 0xff];
    attrs.extend_from_slice(&3_u32.to_le_bytes());
    attrs.extend_from_slice(b"abc");
    attrs.push(0x16);
    attrs.extend_from_slice(&u16::MAX.to_le_bytes());
    attrs.extend_from_slice(&2_u32.to_le_bytes());
    attrs.extend_from_slice(&[b'x', 0, b'y', 0]);
    attrs.push(0);
    // Opaque attribute 28 precedes UV attribute 27.
    attrs.extend_from_slice(&[28, 2]);
    for f in [9.0_f32, 9.0, 9.0, 9.0] {
        attrs.extend_from_slice(&f.to_le_bytes());
    }
    attrs.extend_from_slice(&[27, 2]);
    for f in [0.1_f32, 0.2, 0.3, 0.4] {
        attrs.extend_from_slice(&f.to_le_bytes());
    }
    attrs.push(0);

    let uvs = parse_shell_uvs(&attrs, 2, (19, 10)).expect("uvs after extended 99 and 28");
    assert_near(uvs[0][0], 0.1);
    assert_near(uvs[0][1], 0.2);
    assert_near(uvs[1][0], 0.3);
    assert_near(uvs[1][1], 0.4);
}

#[test]
fn inactive_config_skipped_and_colour_map_scoped_to_segment() {
    let mut s = Stream::new();
    s.header(0).camera("default");
    // Inactive config0 carries an image and colour map.
    s.open("config0");
    s.raw(&[b'V', 0xff, 0x00, 0xff, 0xff, 0x00, 0x00, 0x03, 0x00]);
    s.open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    image_record(&mut s, "inactive_img", &sample_jpeg(99));
    s.open("inactive_sub").colour([255, 0, 255]).close();
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    // Active config1 has sibling segment setting a colour map and body0 using ColourByIndex(0).
    s.open("config1");
    s.open("palette_holder");
    s.raw(&[0x0c, 0, 1, 0, 0, 0, 255, 0, 0]);
    s.close();
    s.open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    texture_def(&mut s, "t_bad", "inactive_img");
    s.material("diffuse texture=(t_bad)");
    s.raw(&[b'8', 1, 0]);
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &box_uv_tail());
    s.separator().trailer_and_end();

    let ir = decode_bytes(&part_package(&s.into_bytes()));
    assert!(
        ir.model.assets.is_empty(),
        "inactive config image leaked into active model"
    );
    let body_has_red = ir.model.appearances.iter().any(|a| {
        a.base_color
            .is_some_and(|c| c.r() > 0.9 && c.g() < 0.1 && c.b() < 0.1)
    });
    assert!(
        !body_has_red,
        "sibling segment colour map leaked into body0"
    );
}

#[test]
fn colour_map_rejects_nonzero_format_and_truncated_bytes() {
    use crate::hsf::tree::decode_colour_map;

    assert_eq!(decode_colour_map(1, 1, &[255, 0, 0]), None);
    assert_eq!(decode_colour_map(0, 2, &[255, 0, 0]), None);
    assert_eq!(decode_colour_map(0, 1, &[1, 2, 3]), Some(vec![[1, 2, 3]]));
}

#[test]
fn material_xml_duplicate_differing_entity_reports_override_dropped() {
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0")
        .open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    s.open("instance0").open("part");
    s.open("/include library/shared/body0");
    for _ in 0..6 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.include("/include library/shared/body0");
    s.close().close().close().close().close().close().close();
    s.separator();
    emit_box_shells(&mut s, 0, &[]);
    s.separator().trailer_and_end();

    let model = emodel_with("19.10", &[], &zlib_stored(&s.into_bytes()), &[]);
    let xml = r#"<Materials>
  <Entity name="shared/body0"><Material><MaterialProps Transparency="0"/></Material></Entity>
  <Entity name="shared/body0"><Material><MaterialProps Transparency="0.5"/></Material></Entity>
</Materials>"#;
    let pkg = archive(&[
        RawEntry::stored("eModel", &model),
        RawEntry::stored("materials.xml", xml.as_bytes()),
    ]);
    let (_, losses) = decode_with_report(&pkg);
    assert!(losses
        .iter()
        .any(|l| l.code == crate::loss::EdrawingsLossCode::AppearanceOverrideDropped.kind()));
}

fn lock_face_colour_record(s: &mut Stream) {
    s.raw(b"R");
    s.raw(&0x10_0000_u32.to_le_bytes());
    s.raw(&0x10_0000_u32.to_le_bytes());
    s.raw(&4_u32.to_le_bytes());
    s.raw(&4_u32.to_le_bytes());
    s.raw(&1_u32.to_le_bytes());
    s.raw(&1_u32.to_le_bytes());
    s.raw(&0_u32.to_le_bytes());
}

#[derive(Clone, Copy)]
struct PrecedenceCase {
    as_assembly: bool,
    node_colour: Option<[u8; 3]>,
    ds_colour: Option<&'static str>,
    node_texture: bool,
    lock: bool,
    non_current_ds: Option<&'static str>,
}

fn build_precedence_stream(case: PrecedenceCase) -> Vec<u8> {
    let PrecedenceCase {
        as_assembly,
        node_colour,
        ds_colour,
        node_texture,
        lock,
        non_current_ds,
    } = case;
    let mut s = Stream::new();
    s.header(0).camera("default");
    s.open("config0");
    if ds_colour.is_some() || non_current_ds.is_some() {
        s.open("displaystates");
        s.user_option("current=disp0");
        let target = if as_assembly {
            "assempart0"
        } else {
            "instance0"
        };
        s.open("disp0");
        if let Some(colour) = ds_colour {
            s.open("comp0")
                .user_option(&format!("path={target},vis=on,color={colour}"))
                .close();
        }
        s.close();
        if let Some(colour) = non_current_ds {
            s.open("disp1");
            s.open("comp0")
                .user_option(&format!("path={target},vis=on,color={colour}"))
                .close();
            s.close();
        }
        s.close();
    }
    s.open("sheet0")
        .open("view0")
        .open("3dmodel")
        .open("includes");
    let node_name = if as_assembly {
        "assempart0"
    } else {
        "instance0"
    };
    s.open(node_name);
    if let Some(rgb) = node_colour {
        s.colour(rgb);
    }
    if node_texture {
        texture_def(&mut s, "ntex", "nimg");
        image_record(&mut s, "nimg", &sample_jpeg(42));
        s.material("diffuse texture=(ntex)");
    }
    if lock {
        lock_face_colour_record(&mut s);
    }
    s.open("part");
    s.open("/include library/shared/body0");
    // Body colour green; sub0 red; sub1 has no own colour.
    s.colour([0, 255, 0]);
    s.open("body0sub0").colour([255, 0, 0]);
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close();
    s.open("body0sub1");
    for _ in 0..3 {
        s.shell_placeholder().slot();
    }
    s.close().close();
    s.include("/include library/shared/body0");
    s.close().close();
    if as_assembly {
        s.open("assempart1").open("part");
        s.open("/include library/shared/body1")
            .colour([128, 128, 128]);
        for _ in 0..6 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.include("/include library/shared/body1");
        s.close().close();
    }
    s.close().close().close().close().close();
    s.separator();
    let uv_tail = if node_texture {
        box_uv_tail()
    } else {
        Vec::new()
    };
    emit_box_shells(&mut s, 0, &uv_tail);
    if as_assembly {
        emit_box_shells(&mut s, 6, &[]);
    }
    s.separator().trailer_and_end();
    part_package(&s.into_bytes())
}

fn face_colours_for_body0(ir: &CadIr, is_assembly: bool) -> Vec<Option<[u8; 3]>> {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    use cadmpeg_ir::references::InstanceTarget;

    let body0 = &ir.geometry.bodies[0];
    let path = is_assembly.then(|| {
        OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(ir.model.occurrences[0].id.clone()),
            configuration: None,
        }])
    });
    let body_regions: std::collections::BTreeSet<_> = ir
        .geometry
        .regions
        .iter()
        .filter(|r| r.body == body0.id)
        .map(|r| &r.id)
        .collect();
    let body_shells: std::collections::BTreeSet<_> = ir
        .geometry
        .shells
        .iter()
        .filter(|sh| body_regions.contains(&sh.region))
        .map(|sh| &sh.id)
        .collect();
    let mut cols: Vec<Option<[u8; 3]>> = ir
        .geometry
        .faces
        .iter()
        .filter(|f| body_shells.contains(&f.shell))
        .map(|f| {
            let target = InstanceTarget {
                entity: AppearanceTarget::Face(f.id.clone()),
                path: path.clone(),
                state: None,
            };
            ir.effective_display_color(&target).unwrap().map(|c| {
                let to_u8 = |v: f64| {
                    (0_u8..=255)
                        .find(|&b| (f64::from(b) / 255.0 - v).abs() < 0.5 / 255.0 + 1.0e-6)
                        .unwrap()
                };
                [to_u8(c.r()), to_u8(c.g()), to_u8(c.b())]
            })
        })
        .collect();
    cols.sort();
    cols
}

#[test]
fn part_and_assembly_agree_across_node_ds_texture_and_lock_matrix() {
    for node_colour in [false, true] {
        for ds_colour in [false, true] {
            for node_texture in [false, true] {
                for lock in [false, true] {
                    let part_ir = decode_bytes(&build_precedence_stream(PrecedenceCase {
                        as_assembly: false,
                        node_colour: node_colour.then_some([0, 0, 255]),
                        ds_colour: ds_colour.then_some("1 1 0"),
                        node_texture,
                        lock,
                        non_current_ds: None,
                    }));
                    let asm_ir = decode_bytes(&build_precedence_stream(PrecedenceCase {
                        as_assembly: true,
                        node_colour: node_colour.then_some([0, 0, 255]),
                        ds_colour: ds_colour.then_some("1 1 0"),
                        node_texture,
                        lock,
                        non_current_ds: None,
                    }));
                    let part_cols = face_colours_for_body0(&part_ir, false);
                    let asm_cols = face_colours_for_body0(&asm_ir, true);
                    let expected = if lock && ds_colour {
                        vec![Some([255, 255, 0]); 6]
                    } else if lock && node_colour {
                        vec![Some([0, 0, 255]); 6]
                    } else {
                        let mut v = vec![Some([0, 255, 0]); 3];
                        v.extend(vec![Some([255, 0, 0]); 3]);
                        v.sort();
                        v
                    };
                    assert_eq!(
                        part_cols, expected,
                        "part mismatch node_colour={node_colour} ds_colour={ds_colour} node_texture={node_texture} lock={lock}"
                    );
                    assert_eq!(
                        asm_cols, expected,
                        "assembly mismatch node_colour={node_colour} ds_colour={ds_colour} node_texture={node_texture} lock={lock}"
                    );
                    assert_eq!(part_cols, asm_cols);
                }
            }
        }
    }

    // Non-current display state respects face-colour lock just like the occurrence binding.
    for lock in [false, true] {
        let ir = decode_bytes(&build_precedence_stream(PrecedenceCase {
            as_assembly: true,
            node_colour: None,
            ds_colour: None,
            node_texture: false,
            lock,
            non_current_ds: Some("0 1 1"),
        }));
        let disp1 = ir
            .design
            .arrangements
            .iter()
            .find(|a| {
                a.name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("disp1")
            })
            .expect("disp1");
        let prec = disp1.appearances[0].appearance.as_ref().unwrap().precedence;
        let expected_prec = if lock {
            AppearancePrecedence::Outer
        } else {
            AppearancePrecedence::Nearest
        };
        assert_eq!(prec, expected_prec, "disp1 precedence for lock={lock}");
    }
}

#[test]
fn style_lookup_uses_single_exact_index_and_stays_linear() {
    use super::{index_tree, resolve_style_segment, StyleMatch};
    use crate::hsf::structure::Structure;
    use crate::hsf::tree::{SegmentId, SegmentTree};

    let mut s = Stream::new();
    s.open("config0").open("part0").open("body0");
    s.open("../lit_tex").close();
    s.style("../lit_tex");
    s.style("../texturedefs");
    s.style("texturedefs");
    s.style("/include library/shared/texturedefs");
    s.close().close();
    s.open("dup").close();
    s.open("dup").close();
    s.style("dup");
    s.close();
    s.open("include library")
        .open("shared")
        .open("texturedefs")
        .close()
        .close()
        .close();
    s.raw(b"z");
    let bytes = s.into_bytes();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, view) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let index = index_tree(&tree, &structure);
    let find = |name: &str| {
        (0..tree.segments.len())
            .map(SegmentId)
            .find(|&id| tree.segments[id.0].name == name)
            .unwrap()
    };
    let config0 = find("config0");
    let body0 = find("body0");
    let lit_tex = find("../lit_tex");
    let texdefs = find("texturedefs");

    assert_eq!(
        resolve_style_segment(&index, body0, "../lit_tex"),
        StyleMatch::Unique(lit_tex)
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "/include library/shared/texturedefs"),
        StyleMatch::Unique(texdefs)
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "../texturedefs"),
        StyleMatch::None
    );
    assert_eq!(
        resolve_style_segment(&index, body0, "texturedefs"),
        StyleMatch::None
    );
    assert_eq!(
        resolve_style_segment(&index, config0, "dup"),
        StyleMatch::Ambiguous
    );
}

#[test]
fn seg_app_stores_only_segments_with_appearance_data() {
    use super::{index_tree, SegmentAppearance};
    use crate::hsf::structure::Structure;
    use crate::hsf::tree::SegmentTree;

    let size = std::mem::size_of::<SegmentAppearance>();
    eprintln!(
        "SegmentAppearance size={size} bytes; 1_000_000 empty={} bytes",
        size * 1_000_000
    );

    let mut s = Stream::new();
    s.open("config0");
    for i in 0..100 {
        s.open(&format!("empty{i}")).user_option("name=x").close();
    }
    s.open("coloured").colour([255, 0, 0]).close();
    s.close().raw(b"z");
    let bytes = s.into_bytes();
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, view) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let index = index_tree(&tree, &structure);
    assert_eq!(index.seg_app.len(), 1);
}

#[test]
fn intern_image_asset_charges_before_copying_bytes() {
    use super::{Emitter, ParsedImage};
    use crate::hsf::tree::ClaimedSide;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let mut policy = DecodePolicy::default();
    policy.limits.max_retained_bytes = 4;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut emitter = Emitter {
        appearance_cache: std::collections::BTreeMap::new(),
        asset_cache: std::collections::BTreeMap::new(),
        style_cache: std::collections::HashMap::new(),
        texture_notes: std::collections::BTreeMap::new(),
        next_binding: 0,
        next_asset: 0,
    };
    let mut ir = CadIr::empty();
    let mut claimed = ClaimedSide::default();
    let raw_pixels = [1_u8; 16];
    let image = ParsedImage {
        offset: 0,
        name: "raw".to_owned(),
        compression: 0,
        data: &raw_pixels,
        alpha: None,
        reopened_id: None,
    };
    let mut admitted = 0_u64;
    let err = emitter.intern_image_asset(&ctx, &mut ir, &image, &mut claimed, &mut admitted);
    assert!(err.is_err(), "expected resource limit error");
    assert!(
        emitter.texture_notes.is_empty(),
        "expected charge before copying/recording notes, got {:?}",
        emitter.texture_notes
    );
}

#[test]
fn rollback_assets_since_resets_running_entity_total() {
    use super::{AppearanceContext, ParsedImage};
    use crate::hsf::emit::NodeMatcher;
    use crate::hsf::structure::Structure;
    use crate::hsf::tree::{ClaimedSide, SegmentTree};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    let bytes = b"z";
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let tree =
        SegmentTree::collect(&ctx, View::over_retained(bytes), Grammar::new(19, 10)).unwrap();
    let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
    let matcher = NodeMatcher::new(&structure);
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let mut app_ctx =
        AppearanceContext::new(&ctx, &tree, &structure, &matcher, None, &ir, &mut losses).unwrap();
    let mut claimed = ClaimedSide::default();
    let mut admitted = 0_u64;
    let prev_assets = ir.model.assets.len();
    let jpg = sample_jpeg(5);
    let image = ParsedImage {
        offset: 1,
        name: "img".to_owned(),
        compression: 2,
        data: &jpg,
        alpha: None,
        reopened_id: None,
    };
    let asset = app_ctx
        .emitter
        .intern_image_asset(&ctx, &mut ir, &image, &mut claimed, &mut admitted)
        .unwrap();
    assert!(asset.is_some());
    assert_eq!(admitted, 1);
    app_ctx.rollback_assets_since(prev_assets, &mut ir, &mut admitted);
    assert!(ir.model.assets.is_empty());
    assert_eq!(
        admitted,
        u64::try_from(ir.entity_count()).unwrap(),
        "admitted must match ir.entity_count() after rollback"
    );
}

#[test]
fn locked_node_without_colour_keeps_sub_transparency_over_body_colour() {
    for as_assembly in [false, true] {
        let mut s = Stream::new();
        s.header(0).camera("default");
        s.open("config0")
            .open("sheet0")
            .open("view0")
            .open("3dmodel")
            .open("includes");
        let node_name = if as_assembly {
            "assempart0"
        } else {
            "instance0"
        };
        s.open(node_name);
        lock_face_colour_record(&mut s);
        s.open("part");
        s.open("/include library/shared/body0");
        s.colour([0, 255, 0]);
        // sub0 sets only transmission (no colour); sub1 sets neither.
        s.open("body0sub0");
        s.raw(&[b'"', 1, 0x08, 0, 128, 128, 128]);
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close();
        s.open("body0sub1");
        for _ in 0..3 {
            s.shell_placeholder().slot();
        }
        s.close().close();
        s.include("/include library/shared/body0");
        s.close().close();
        if as_assembly {
            s.open("assempart1").open("part");
            s.open("/include library/shared/body1")
                .colour([128, 128, 128]);
            for _ in 0..6 {
                s.shell_placeholder().slot();
            }
            s.close();
            s.include("/include library/shared/body1");
            s.close().close();
        }
        s.close().close().close().close().close();
        s.separator();
        emit_box_shells(&mut s, 0, &[]);
        if as_assembly {
            emit_box_shells(&mut s, 6, &[]);
        }
        s.separator().trailer_and_end();

        let ir = decode_bytes(&part_package(&s.into_bytes()));
        let body0 = &ir.geometry.bodies[0];
        let path = as_assembly.then(|| {
            cadmpeg_ir::design::selection::OccurrencePath(vec![
                cadmpeg_ir::design::selection::PathStep {
                    occurrence: cadmpeg_ir::design::selection::StepRef::Occurrence(
                        ir.model.occurrences[0].id.clone(),
                    ),
                    configuration: None,
                },
            ])
        });
        let regions: std::collections::BTreeSet<_> = ir
            .geometry
            .regions
            .iter()
            .filter(|r| r.body == body0.id)
            .map(|r| &r.id)
            .collect();
        let shells: std::collections::BTreeSet<_> = ir
            .geometry
            .shells
            .iter()
            .filter(|sh| regions.contains(&sh.region))
            .map(|sh| &sh.id)
            .collect();
        let mut rgba: Vec<[u8; 4]> = ir
            .geometry
            .faces
            .iter()
            .filter(|f| shells.contains(&f.shell))
            .map(|f| {
                let target = cadmpeg_ir::references::InstanceTarget {
                    entity: AppearanceTarget::Face(f.id.clone()),
                    path: path.clone(),
                    state: None,
                };
                let c = ir
                    .effective_display_color(&target)
                    .unwrap()
                    .expect("face colour");
                let to_u8 = |v: f64| {
                    (0_u8..=255)
                        .find(|&b| (f64::from(b) / 255.0 - v).abs() < 0.5 / 255.0 + 1.0e-6)
                        .unwrap()
                };
                [to_u8(c.r()), to_u8(c.g()), to_u8(c.b()), to_u8(c.a())]
            })
            .collect();
        rgba.sort_unstable();
        let mut expected = vec![[0, 255, 0, 127]; 3];
        expected.extend(vec![[0, 255, 0, 255]; 3]);
        expected.sort_unstable();
        assert_eq!(rgba, expected, "mismatch for as_assembly={as_assembly}");
    }
}

#[test]
#[ignore = "timing benchmark for 20,000 and 200,000 segments"]
fn style_lookup_benchmark_20k_and_200k() {
    use super::{index_tree, Emitter};
    use crate::hsf::structure::Structure;
    use crate::hsf::tree::{SegmentId, SegmentTree};
    use std::time::Instant;

    for n in [20_000_usize, 200_000_usize] {
        // Case A: n equal names under one parent with n references.
        let mut s = Stream::new();
        s.open("root");
        for _ in 0..n {
            s.open("dup").close();
        }
        for _ in 0..n {
            s.style("dup");
        }
        s.close().raw(b"z");
        let bytes = s.into_bytes();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, view) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let t0 = Instant::now();
        let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
        let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
        let index = index_tree(&tree, &structure);
        let root = SegmentId(1);
        let mut emitter = Emitter {
            appearance_cache: std::collections::BTreeMap::new(),
            asset_cache: std::collections::BTreeMap::new(),
            style_cache: std::collections::HashMap::new(),
            texture_notes: std::collections::BTreeMap::new(),
            next_binding: 0,
            next_asset: 0,
        };
        let mut amb = 0_usize;
        if let Some(app) = index.seg_app.get(&root) {
            for r in &app.style_refs {
                if emitter.resolve_style(&index, root, r) == super::StyleMatch::Ambiguous {
                    amb += 1;
                }
            }
        }
        let elapsed_a = t0.elapsed();
        assert_eq!(amb, n);
        eprintln!("BENCH equal_under_one_parent n={n} elapsed={elapsed_a:?}");

        // Case B: n equal last names under different parents with n references.
        let mut s = Stream::new();
        s.open("root");
        for i in 0..n {
            s.open(&format!("p{i}"))
                .open("leaf")
                .close()
                .style("leaf")
                .close();
        }
        s.close().raw(b"z");
        let bytes = s.into_bytes();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, view) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let t0 = Instant::now();
        let tree = SegmentTree::collect(&ctx, view, Grammar::new(19, 10)).unwrap();
        let structure = Structure::from_tree_with_header(&ctx, &tree, None, None).unwrap();
        let index = index_tree(&tree, &structure);
        let mut emitter = Emitter {
            appearance_cache: std::collections::BTreeMap::new(),
            asset_cache: std::collections::BTreeMap::new(),
            style_cache: std::collections::HashMap::new(),
            texture_notes: std::collections::BTreeMap::new(),
            next_binding: 0,
            next_asset: 0,
        };
        let mut uniq = 0_usize;
        for (&seg_id, app) in &index.seg_app {
            for r in &app.style_refs {
                if matches!(
                    emitter.resolve_style(&index, seg_id, r),
                    super::StyleMatch::Unique(_)
                ) {
                    uniq += 1;
                }
            }
        }
        let elapsed_b = t0.elapsed();
        assert_eq!(uniq, n);
        eprintln!("BENCH equal_last_diff_parents n={n} elapsed={elapsed_b:?}");
    }
}
