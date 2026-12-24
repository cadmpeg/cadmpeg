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
    attrs.extend_from_slice(&[0, 0, 255, 255]);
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
    use super::{
        find_image_for_texture, path_has_component_suffix, resolve_style_segment, TreeIndex,
    };
    use crate::hsf::tree::SegmentId;

    assert!(path_has_component_suffix(
        "include library/shared/texturedefs",
        "shared/texturedefs"
    ));
    assert!(path_has_component_suffix(
        "include library/shared/texturedefs",
        "../texturedefs".trim_start_matches("../")
    ));
    assert!(!path_has_component_suffix(
        "include library/shared/my_texturedefs",
        "texturedefs"
    ));
    assert!(!path_has_component_suffix("texture10", "0"));

    let mut seg_app = vec![SegmentAppearance::default(); 3];
    seg_app[1]
        .texture_defs
        .push(("texture10".to_owned(), "img10".to_owned()));
    seg_app[1].style_refs.push("../texturedefs".to_owned());
    seg_app[2]
        .texture_defs
        .push(("tex".to_owned(), "img_tex".to_owned()));
    let mut path_to_segment = std::collections::BTreeMap::new();
    path_to_segment.insert("config0/my_texturedefs".to_owned(), SegmentId(0));
    path_to_segment.insert(
        "include library/shared/texturedefs".to_owned(),
        SegmentId(2),
    );
    let index = TreeIndex {
        full_paths: vec![
            "config0/my_texturedefs".to_owned(),
            "config0/part0/body0".to_owned(),
            "include library/shared/texturedefs".to_owned(),
        ],
        path_to_segment,
        seg_app,
        body_segments: Vec::new(),
        body_subs: Vec::new(),
        states: Vec::new(),
        images: std::collections::BTreeMap::new(),
        texscale_overrides: 0,
    };
    assert_eq!(find_image_for_texture(&index, SegmentId(1), "0"), None);
    assert_eq!(
        resolve_style_segment(&index, "config0/part0/body0", "../texturedefs"),
        Some(SegmentId(2))
    );
    assert_eq!(
        find_image_for_texture(&index, SegmentId(1), "tex"),
        Some("img_tex".to_owned())
    );
    assert_eq!(
        resolve_style_segment(&index, "config0/part0/body0", "texturedefs"),
        Some(SegmentId(2))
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
