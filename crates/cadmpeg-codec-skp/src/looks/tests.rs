// SPDX-License-Identifier: Apache-2.0
//! Unit tests for `looks` conversion, UV projection, and style mapping.

use cadmpeg_check::validate::validate_neutral;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::appearance::{AppearanceTarget, TextureAssetId};
use cadmpeg_ir::assets::AssetContent;
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::CadIr;

use super::materials::invert_3x3;
use crate::ids;
use crate::loss::SkpLossCode;
use crate::model::builder::ModelBuilder;
use crate::model::{
    DefIdx, DrawFlags, InstanceKind, LineStyle, PbrProperties, Rgba, SkpFamily, SkpTransform,
    Style, Texture, UvMapping,
};
use crate::test_support::minimal_png;
use crate::SkpCodec;

const VERTICAL_TOLERANCE: f64 = 1e-3;
const SINGULAR_EPS: f64 = 1e-12;

fn approx(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn mat_3x3_into_4x4(m: [f64; 9]) -> [f64; 16] {
    [
        m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

/// Independent UV-basis oracle mirroring `SketchUp`'s face-plane rule.
fn face_uv_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let [nx, ny, nz] = normal;
    let cx = -ny;
    let cy = nx;
    let clen = cx.hypot(cy);
    if !clen.is_finite() || clen < VERTICAL_TOLERANCE {
        let xr = if nz >= 0.0 {
            [1.0, 0.0, 0.0]
        } else {
            [-1.0, 0.0, 0.0]
        };
        (xr, [0.0, 1.0, 0.0])
    } else {
        let xr = [cx / clen, cy / clen, 0.0];
        let yr = [
            ny * xr[2] - nz * xr[1],
            nz * xr[0] - nx * xr[2],
            nx * xr[1] - ny * xr[0],
        ];
        (xr, yr)
    }
}

/// Independent UV projection oracle evaluating the stored `matrix_3x3`.
fn compute_face_uv(
    point_in: [f64; 3],
    xr: [f64; 3],
    yr: [f64; 3],
    matrix: Option<[f64; 9]>,
    tile_w_in: f64,
    tile_h_in: f64,
) -> Option<[f64; 2]> {
    if !tile_w_in.is_finite()
        || !tile_h_in.is_finite()
        || tile_w_in.abs() < SINGULAR_EPS
        || tile_h_in.abs() < SINGULAR_EPS
    {
        return None;
    }
    let px = point_in[0] * xr[0] + point_in[1] * xr[1] + point_in[2] * xr[2];
    let py = point_in[0] * yr[0] + point_in[1] * yr[1] + point_in[2] * yr[2];
    let (sx, sy) = match matrix {
        None => (px, py),
        Some(m) => {
            let inv = invert_3x3(m)?;
            let u = px * inv[0] + py * inv[3] + inv[6];
            let v = px * inv[1] + py * inv[4] + inv[7];
            let q = px * inv[2] + py * inv[5] + inv[8];
            if !q.is_finite() || q.abs() < SINGULAR_EPS {
                return None;
            }
            (u / q, v / q)
        }
    };
    let out = [sx / tile_w_in, sy / tile_h_in];
    (out[0].is_finite() && out[1].is_finite()).then_some(out)
}

#[test]
fn face_uv_basis_snaps_horizontal_and_projects_vertical() {
    let (xr_up, yr_up) = face_uv_basis([0.0, 0.0, 1.0]);
    assert_eq!(xr_up, [1.0, 0.0, 0.0]);
    assert_eq!(yr_up, [0.0, 1.0, 0.0]);

    let (xr_dn, yr_dn) = face_uv_basis([0.0, 0.0, -1.0]);
    assert_eq!(xr_dn, [-1.0, 0.0, 0.0]);
    assert_eq!(yr_dn, [0.0, 1.0, 0.0]);

    // Tilt inside 1e-3 snaps to world axes.
    let (xr_tilt, yr_tilt) = face_uv_basis([5e-4, 0.0, 1.0]);
    assert_eq!(xr_tilt, [1.0, 0.0, 0.0]);
    assert_eq!(yr_tilt, [0.0, 1.0, 0.0]);

    let (xr_wall, yr_wall) = face_uv_basis([0.0, -1.0, 0.0]);
    assert!(approx(xr_wall[0], 1.0) && approx(xr_wall[1], 0.0) && approx(xr_wall[2], 0.0));
    assert!(approx(yr_wall[0], 0.0) && approx(yr_wall[1], 0.0) && approx(yr_wall[2], 1.0));
}

#[test]
fn compute_face_uv_handles_default_affine_and_four_pin_perspective() {
    let (xr, yr) = face_uv_basis([0.0, 0.0, 1.0]);

    let def_uv = compute_face_uv([20.0, 30.0, 5.0], xr, yr, None, 10.0, 20.0).unwrap();
    assert!(approx(def_uv[0], 2.0) && approx(def_uv[1], 1.5));

    // Affine mapping for a 10x10 in quad with a 10x20 in tile shifted by (0.1, 0.2).
    let affine = [1.0, 0.0, 0.0, 0.0, 0.5, 0.0, 179.0, -2.0, 1.0];
    let uv0 = compute_face_uv([180.0, 0.0, 100.0], xr, yr, Some(affine), 10.0, 20.0).unwrap();
    let uv1 = compute_face_uv([190.0, 10.0, 100.0], xr, yr, Some(affine), 10.0, 20.0).unwrap();
    assert!(approx(uv0[0], 0.1) && approx(uv0[1], 0.2));
    assert!(approx(uv1[0], 1.1) && approx(uv1[1], 1.2));

    // Perspective 4-pin matrix maps scaled UV pins (sx, sy, 1) * M -> (px*w, py*w, w).
    let persp = [1.0, 0.0, 0.02, 0.0, 1.0, 0.01, 2.0, -1.0, 1.0];
    let tile_w = 10.0;
    let tile_h = 10.0;
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        let sx = u * tile_w;
        let sy = v * tile_h;
        let w = sx * persp[2] + sy * persp[5] + persp[8];
        let px = (sx * persp[0] + sy * persp[3] + persp[6]) / w;
        let py = (sx * persp[1] + sy * persp[4] + persp[7]) / w;
        let got = compute_face_uv([px, py, 0.0], xr, yr, Some(persp), tile_w, tile_h).unwrap();
        assert!(approx(got[0], u) && approx(got[1], v));
    }

    assert!(invert_3x3([1.0, 2.0, 0.0, 2.0, 4.0, 0.0, 0.0, 0.0, 1.0]).is_none());
    assert!(compute_face_uv([0.0, 0.0, 0.0], xr, yr, None, 0.0, 10.0).is_none());

    // Downward-facing horizontal face flips xr to -X, matching SketchUp's plane basis.
    let (xr_dn, yr_dn) = face_uv_basis([0.0, 0.0, -1.0]);
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let rot45 = [s, s, 0.0, -s, s, 0.0, 0.0, 0.0, 1.0];
    let uv_rot = compute_face_uv([10.0, 10.0, 0.0], xr_dn, yr_dn, Some(rot45), 10.0, 10.0).unwrap();
    // Plane coords are (-10, 10); rotating back by -45 deg yields (0, sqrt(200)) / 10 = (0, sqrt(2)).
    assert!(approx(uv_rot[0], 0.0) && approx(uv_rot[1], 2.0_f64.sqrt()));
}

#[test]
fn materials_textures_pbr_and_colorize_map_cleanly_with_budget_protection() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let png = minimal_png();

    // Opacity enabled: opacity=0.3 (ModelBuilder stores opacity directly in `alpha`).
    let glass = b.add_material(
        10,
        "Glass30",
        Rgba {
            r: 40,
            g: 120,
            b: 200,
            a: 255,
        },
    );
    // Opacity disabled with alpha byte < 255 -> treated as opaque with loss note.
    let alpha_ignored = b.add_material(
        11,
        "AlphaIgnored",
        Rgba {
            r: 100,
            g: 150,
            b: 200,
            a: 80,
        },
    );
    // Colorized shift texture with shared image member.
    let colorized = b.add_material(
        12,
        "TileShift",
        Rgba {
            r: 200,
            g: 100,
            b: 50,
            a: 255,
        },
    );
    // PBR material sharing diffuse image with colorized material.
    let pbr = b.add_material(
        13,
        "StonePbr",
        Rgba {
            r: 180,
            g: 170,
            b: 160,
            a: 255,
        },
    );
    // Disabled non-default PBR scalar factors (must not leak as active shader props).
    let disabled_pbr = b.add_material(
        14,
        "MattePlastic",
        Rgba {
            r: 30,
            g: 30,
            b: 30,
            a: 255,
        },
    );

    let mut model = b.build();
    model.materials[glass.index()].use_alpha = true;
    model.materials[glass.index()].alpha = Some(0.3);
    model.materials[alpha_ignored.index()].use_alpha = false;
    model.materials[alpha_ignored.index()].alpha = Some(0.5);

    let shared_tex = Texture {
        filename: Some(r"dir\sub\tile.png".to_owned()),
        member_path: Some("materials/shared/tile.png".to_owned()),
        width_inches: Some(10.0),
        height_inches: Some(20.0),
        mime: Some("image/png".to_owned()),
        image_bytes: Some(png.clone()),
    };
    let cmat = &mut model.materials[colorized.index()];
    cmat.kind = Some(2);
    cmat.colorized = true;
    cmat.colorize_type = Some(0);
    cmat.avg_color = Some(Rgba {
        r: 128,
        g: 128,
        b: 128,
        a: 255,
    });
    cmat.texture = Some(shared_tex.clone());

    let pmat = &mut model.materials[pbr.index()];
    pmat.kind = Some(1);
    pmat.texture = Some(shared_tex);
    pmat.pbr = Some(PbrProperties {
        metallic_enabled: Some(true),
        metallic_factor: Some(0.25),
        metallic_texture: Some(Texture {
            filename: Some("metal.png".to_owned()),
            member_path: Some("materials/StonePbr/metal.png".to_owned()),
            width_inches: Some(24.0),
            height_inches: Some(12.0),
            mime: None,
            image_bytes: Some(png.clone()),
        }),
        roughness_enabled: Some(true),
        roughness_factor: Some(0.6),
        roughness_texture: None,
        normal_enabled: Some(true),
        normal_scale: Some(0.8),
        normal_style: Some(1),
        normal_texture: Some(Texture {
            filename: Some("norm.png".to_owned()),
            member_path: Some("materials/StonePbr/norm.png".to_owned()),
            width_inches: Some(24.0),
            height_inches: Some(12.0),
            mime: None,
            image_bytes: Some(png.clone()),
        }),
        ao_enabled: Some(true),
        ao_strength: Some(0.9),
        ao_texture: None,
    });

    let dmat = &mut model.materials[disabled_pbr.index()];
    dmat.pbr = Some(PbrProperties {
        metallic_enabled: Some(false),
        metallic_factor: Some(0.1),
        roughness_enabled: Some(false),
        roughness_factor: Some(0.25),
        ..PbrProperties::default()
    });
    // Also confirm disabled default factor (1.0) on a workflow="1" material does not leak.
    let mut workflow_one = model.materials[disabled_pbr.index()].clone();
    workflow_one.entity_id = 15;
    workflow_one.name = "RoughOnly".to_owned();
    workflow_one.xml = Some(
        r#"<materialDocument xmlns:mat="http://example.invalid/mat"><mat:material name="RoughOnly" workflow="1"><mat:pbrMR xScale="1" yScale="1"><mat:enable_metalness>0</mat:enable_metalness><mat:enable_roughness>1</mat:enable_roughness><mat:metallicFactor>1</mat:metallicFactor><mat:roughnessFactor>0.4</mat:roughnessFactor></mat:pbrMR></mat:material></materialDocument>"#
            .to_owned(),
    );
    workflow_one.pbr = Some(PbrProperties {
        metallic_enabled: Some(false),
        metallic_factor: Some(1.0),
        roughness_enabled: Some(true),
        roughness_factor: Some(0.4),
        ..PbrProperties::default()
    });
    model.materials.push(workflow_one);

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    // Shared diffuse image deduplicated: 1 shared diffuse + 1 metallic + 1 normal = 3 assets.
    assert_eq!(ir.model.assets.len(), 3);
    assert!(ir.model.assets.iter().all(|a| {
        a.name
            .as_ref()
            .is_some_and(|n| !n.as_str().contains('\\') && !n.as_str().contains("sub"))
    }));

    let g_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(10))
        .unwrap();
    assert!(approx(g_app.base_color.unwrap().a.get(), 0.3));
    assert!(approx(g_app.properties.get("opacity").unwrap().get(), 0.3));

    let a_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(11))
        .unwrap();
    assert!(approx(a_app.base_color.unwrap().a.get(), 1.0));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::MaterialAlphaIgnored.matches(l)));

    let c_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(12))
        .unwrap();
    assert_eq!(c_app.textures.len(), 1);
    assert_eq!(c_app.textures[0].paths, ["tile.png"]);
    assert!(approx(
        c_app.textures[0].mapping.real_world_scale_x.unwrap().get(),
        254.0
    ));
    assert!(approx(
        c_app.textures[0].mapping.real_world_scale_y.unwrap().get(),
        508.0
    ));
    assert!(matches!(
        c_app.textures[0].asset_guid,
        TextureAssetId::Asset(_)
    ));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::ColorizedTexture.matches(l)));

    let p_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(13))
        .unwrap();
    assert_eq!(p_app.textures.len(), 3);
    assert!(
        p_app
            .textures
            .iter()
            .any(|t| t.slot == "normal"
                && t.bump.as_ref().is_some_and(|b| b.normal_map == Some(true)))
    );
    assert!(approx(
        p_app.properties.get("metallic").unwrap().get(),
        0.25
    ));
    assert!(approx(
        p_app.properties.get("roughness").unwrap().get(),
        0.6
    ));

    let d_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(14))
        .unwrap();
    assert!(!d_app.properties.contains_key("metallic"));
    assert!(!d_app.properties.contains_key("roughness"));
    let disabled_loss = losses
        .iter()
        .find(|l| SkpLossCode::PbrDisabledValues.matches(l))
        .expect("expected PbrDisabledValues loss");
    assert_eq!(disabled_loss.count, Some(1));

    let w_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == ids::appearance_id(15))
        .unwrap();
    assert!(!w_app.properties.contains_key("metallic"));
    assert!(approx(
        w_app.properties.get("roughness").unwrap().get(),
        0.4
    ));

    // Tiny retained-byte budget rejects the mandatory appearance allocation.
    let arena2 = DecodeArena::new();
    let mut tiny = DecodePolicy::service();
    tiny.limits.max_retained_bytes = 8;
    let (ctx2, _) = DecodeContext::from_root_bytes(&[], &arena2, &tiny).unwrap();
    let mut ir2 = CadIr::empty();
    let mut losses2 = Vec::new();
    let err = super::apply(
        &ctx2,
        SkpCodec.native_token(),
        &model,
        &mut ir2,
        &mut losses2,
    )
    .expect_err("tiny budget rejects retained appearance");
    assert!(matches!(
        err,
        cadmpeg_core::CodecError::ResourceLimit(l)
            if l.dimension == cadmpeg_core::decode::ResourceDimension::RetainedBytes
    ));

    // Budget fitting appearances but not a large texture produces TextureOverBudget without aborting.
    let mut b3 = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let big_mat = b3.add_material(
        40,
        "BigTex",
        Rgba {
            r: 200,
            g: 200,
            b: 200,
            a: 255,
        },
    );
    let mut model3 = b3.build();
    let mut big_png = minimal_png();
    big_png.resize(2048, 0);
    model3.materials[big_mat.index()].texture = Some(Texture {
        filename: Some("big.png".to_owned()),
        member_path: Some("materials/BigTex/big.png".to_owned()),
        width_inches: Some(12.0),
        height_inches: Some(12.0),
        mime: None,
        image_bytes: Some(big_png),
    });
    let arena3 = DecodeArena::new();
    let mut tight = DecodePolicy::service();
    tight.limits.max_retained_bytes = 512;
    let (ctx3, _) = DecodeContext::from_root_bytes(&[], &arena3, &tight).unwrap();
    let mut ir3 = CadIr::empty();
    let mut losses3 = Vec::new();
    super::apply(
        &ctx3,
        SkpCodec.native_token(),
        &model3,
        &mut ir3,
        &mut losses3,
    )
    .unwrap();
    assert!(ir3.model.assets.is_empty());
    assert!(losses3
        .iter()
        .any(|l| SkpLossCode::TextureOverBudget.matches(l)));
}

#[test]
fn styles_tags_and_face_uv_mappings_emit_native_records_and_one_loss_per_kind() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let red = b.add_material(
        20,
        "Red",
        Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        },
    );
    let wall = b.add_layer(
        30,
        "Walls",
        true,
        Some(Rgba {
            r: 10,
            g: 20,
            b: 30,
            a: 255,
        }),
    );
    let def = b.add_definition(40, crate::model::DefinitionKind::Component, "Box");
    let v0 = b.add_vertex(def, 100, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(def, 101, [10.0, 0.0, 0.0]);
    let v2 = b.add_vertex(def, 102, [0.0, 10.0, 0.0]);
    let e0 = b.add_edge(def, 200, v0, v1, DrawFlags::default(), Some(wall));
    let e1 = b.add_edge(def, 201, v1, v2, DrawFlags::default(), Some(wall));
    let e2 = b.add_edge(def, 202, v2, v0, DrawFlags::default(), Some(wall));
    let f0 = b.add_face(
        def,
        300,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [Some(red), Some(red)],
        Some(wall),
    );
    let _inst = b.add_instance(
        DefIdx::ROOT,
        400,
        InstanceKind::Component,
        def,
        SkpTransform::identity(),
        (Some("Painted"), Some(red), Some(wall)),
    );

    let mut model = b.build();
    model.line_styles.push(LineStyle {
        entity_id: 50,
        persistent_id: None,
        name: "Dash".to_owned(),
        pattern: "12.0, -6.0".to_owned(),
        width_scale: Some(2.0),
        length_scale: Some(1.0),
        line_type: Some(0xFF00_0000),
        user_flag: true,
    });
    model.layers[wall.index()].line_style = Some(crate::model::LineStyleIdx(0));
    model.definitions[def.index()].thumbnail_path = Some("thumbnails/Box.png".to_owned());
    model.definitions[def.index()].uv_mappings.push(UvMapping {
        samples: vec![([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])],
        matrix: Some(mat_3x3_into_4x4([
            1.0, 0.0, 0.02, 0.0, 1.0, 0.0, 2.0, 3.0, 1.0,
        ])),
        plane_vec: None,
        source_tag: Some(0x1127),
    });
    model.definitions[def.index()].faces[f0.index()].front_uv = Some(crate::model::UvMappingIdx(0));
    model.styles.push(Style {
        entity_id: 60,
        persistent_id: None,
        guid: None,
        name: "Style".to_owned(),
        description: "Test style".to_owned(),
        path: Some("dir/style.style".to_owned()),
        member_path: None,
        xml: Some(
            r#"<styleDocument><style name="Style">
                <item id="1002"><variant type="4">0</variant></item>
                <item id="2002"><variant type="4">-16711936</variant></item>
                <item id="4000"><variant type="4">-1</variant></item>
                <item id="5000"><variant type="1">1</variant></item>
                <item id="5001"><variant type="13"><wmlist count="2"><screenimages>
                    <screenimage name="&lt;MODEL SPACE&gt;"/>
                    <screenimage name="Logo" info_filename="dir/secret/logo.png" position="2">
                        <images><image id="1" path="watermarks/Logo.png"/></images>
                    </screenimage>
                </screenimages></wmlist></variant></item>
                <item id="7011"><variant type="1">0</variant></item>
            </style></styleDocument>"#
                .to_owned(),
        ),
        properties: std::collections::BTreeMap::new(),
    });
    model.selected_style = Some(crate::model::StyleIdx(0));
    // Working copy overrides Color by Tag to enabled.
    model.working_style_xml = Some(
        r#"<styleDocument><style name="Style">
            <item id="7011"><variant type="1">1</variant></item>
        </style></styleDocument>"#
            .to_owned(),
    );

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    // Without emitted geometry/occurrences, dangling bindings are skipped safely.
    assert!(ir.model.appearance_bindings.is_empty());
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::BackFaceMaterial.matches(l)));
    assert!(losses.iter().any(|l| SkpLossCode::FaceUvMapping.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::TagColorNative.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::TagLineStyleNative.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::ColorByTagActive.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleFaceColors.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleEdgeSettings.matches(l)));
    assert!(losses.iter().any(|l| SkpLossCode::StyleBackdrop.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleWatermarks.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleRenderSettings.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::ComponentThumbnailsSkipped.matches(l)));

    let ns = ir.native.namespace_any("skp").unwrap();
    let style_rec = &ns.arenas().get("styles").unwrap()[0];
    let json_text = style_rec.canonical_json_view();
    assert!(json_text.contains("dir/style.style"));
    assert!(json_text.contains("Logo.png"));

    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            ids::root_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        ));
    let report = validate_neutral(&ir).unwrap();
    assert!(
        report.findings.is_empty(),
        "unexpected findings: {:?}",
        report.findings
    );
}

#[test]
fn embedded_asset_preserves_original_bytes_verbatim() {
    let raw = vec![
        0x47, 0x49, 0x46, 0x38, 0x39, 0x61, 1, 0, 1, 0, 0, 0, 0, 0x3B,
    ];
    let mut b = ModelBuilder::new(SkpFamily::Classic, "17.0.1");
    let mat = b.add_material(
        1,
        "AnimGif",
        Rgba {
            r: 128,
            g: 128,
            b: 128,
            a: 255,
        },
    );
    let mut model = b.build();
    model.materials[mat.index()].texture = Some(Texture {
        filename: Some("pattern.gif".to_owned()),
        member_path: None,
        width_inches: Some(4.0),
        height_inches: Some(4.0),
        mime: None,
        image_bytes: Some(raw.clone()),
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    let AssetContent::Embedded { data } = &ir.model.assets[0].content else {
        panic!("expected embedded asset");
    };
    assert_eq!(data.as_bytes(), raw.as_slice());
    assert_eq!(
        ir.model.assets[0].media_type.as_ref().unwrap().as_str(),
        "image/gif"
    );
}

#[test]
fn sketchy_npr_edge_and_rendering_options_fallback_map_natively() {
    let b = ModelBuilder::new(SkpFamily::Vff, "27.0.1");
    let mut model = b.build();
    model.styles.push(Style {
        entity_id: 70,
        persistent_id: None,
        guid: None,
        name: "Sketchy".to_owned(),
        description: String::new(),
        path: None,
        member_path: None,
        xml: Some(
            r#"<styleDocument xmlns:n0="urn:skp"><n0:style name="Sketchy">
                <n0:item id="1013"><n0:variant type="13"><n0:nprEdge dropoutLength="2" fadeFactor="0.5" width="3" useHalo="1" haloLength="4" numProtos="2"><n0:lengths><n0:length>10</n0:length><n0:length>20</n0:length></n0:lengths></n0:nprEdge></n0:variant></n0:item>
            </n0:style></styleDocument>"#
                .to_owned(),
        ),
        properties: std::collections::BTreeMap::new(),
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();
    let ns = ir.native.namespace_any("skp").unwrap();
    let style_json = ns.arenas().get("styles").unwrap()[0].canonical_json_view();
    assert!(style_json.contains("dropout_length"));
    assert!(style_json.contains("10"));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::StyleEdgeSettings.matches(l)));

    // Legacy classic files without CSkpStyle fall back to rendering_options.
    let mut legacy = ModelBuilder::new(SkpFamily::Classic, "5.0.1").build();
    legacy.rendering_options = Some(crate::model::RenderingOptions {
        face_front_color: Some(Rgba {
            r: 255,
            g: 255,
            b: 255,
            a: 255,
        }),
        background_color: Some(Rgba {
            r: 200,
            g: 210,
            b: 220,
            a: 255,
        }),
        edge_display_mode: Some(1),
        display_color_by_layer: Some(true),
        ..crate::model::RenderingOptions::default()
    });
    let arena2 = DecodeArena::new();
    let (ctx2, _) = DecodeContext::from_root_bytes(&[], &arena2, &policy).unwrap();
    let mut ir2 = CadIr::empty();
    let mut losses2 = Vec::new();
    super::apply(
        &ctx2,
        SkpCodec.native_token(),
        &legacy,
        &mut ir2,
        &mut losses2,
    )
    .unwrap();
    ctx2.finish_session().unwrap();
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::StyleFaceColors.matches(l)));
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::StyleBackdrop.matches(l)));
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::StyleEdgeSettings.matches(l)));
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::ColorByTagActive.matches(l)));
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::StyleRenderSettings.matches(l)));
}

#[test]
fn face_edge_and_occurrence_bindings_preserve_inheritance_without_copying() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "26.1.0");
    let red = b.add_material(
        20,
        "Red",
        Rgba {
            r: 255,
            g: 0,
            b: 0,
            a: 255,
        },
    );
    let blue = b.add_material(
        21,
        "Blue",
        Rgba {
            r: 0,
            g: 0,
            b: 255,
            a: 255,
        },
    );
    let def = b.add_definition(40, crate::model::DefinitionKind::Component, "Panel");
    let v0 = b.add_vertex(def, 100, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(def, 101, [10.0, 0.0, 0.0]);
    let v2 = b.add_vertex(def, 102, [0.0, 10.0, 0.0]);
    let e0 = b.add_edge(def, 200, v0, v1, DrawFlags::default(), None);
    let e1 = b.add_edge(def, 201, v1, v2, DrawFlags::default(), None);
    let e2 = b.add_edge(def, 202, v2, v0, DrawFlags::default(), None);
    let _f_painted = b.add_face(
        def,
        300,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [Some(red), None],
        None,
    );
    let _f_inherited = b.add_face(
        def,
        301,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let _inst = b.add_instance(
        DefIdx::ROOT,
        400,
        InstanceKind::Component,
        def,
        SkpTransform::identity(),
        (Some("BluePanel"), Some(blue), None),
    );
    let mut model = b.build();
    model.definitions[def.index()].edges[e0.index()].material = Some(red);

    let mut ir = CadIr::empty();
    let root_id = ids::root_definition_id();
    let def_id = ids::definition_id(40);
    let occ_id = ids::occurrence_id(0, 400);
    let fid_painted = ids::face_id(40, 300);
    let eid = ids::edge_id(40, 200);
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            root_id.clone(),
            cadmpeg_ir::ExternalDocument::default(),
        ));
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            def_id.clone(),
            cadmpeg_ir::ExternalDocument::default(),
        ));
    ir.model
        .occurrences
        .push(cadmpeg_ir::products::Occurrence::new(
            occ_id.clone(),
            def_id,
            None,
        ));
    ir.model.product_definitions[0]
        .occurrences
        .push(occ_id.clone());
    ir.geometry.faces.push(cadmpeg_ir::topology::Face::new(
        fid_painted.clone(),
        ids::shell_id(40, 300),
        ids::surface_id(40, 300),
        cadmpeg_ir::topology::Sense::Forward,
        cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
    ));
    ir.geometry.edges.push(cadmpeg_ir::topology::Edge::new(
        eid.clone(),
        cadmpeg_ir::topology::EdgeCarrier::unbounded(None),
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    let face_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Face(fid_painted.clone()))
        .unwrap();
    assert_eq!(face_binding.precedence, None);
    assert_eq!(face_binding.appearance, ids::appearance_id(20));

    let edge_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Edge(eid.clone()))
        .unwrap();
    assert_eq!(edge_binding.precedence, None);

    let occ_binding = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| b.target.entity == AppearanceTarget::Occurrence(occ_id.clone()))
        .unwrap();
    assert_eq!(occ_binding.precedence, Some(AppearancePrecedence::Nearest));
    assert_eq!(occ_binding.appearance, ids::appearance_id(21));
    assert_eq!(ir.model.appearances.len(), 2);
    assert_eq!(ir.model.appearance_bindings.len(), 3);
}

#[test]
fn record_uv_mapping_emits_perspective_matrix_and_flags_singular_and_over_budget() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "26.0.1");
    let def = b.add_definition(40, crate::model::DefinitionKind::Component, "UVPanel");
    let v0 = b.add_vertex(def, 100, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(def, 101, [10.0, 0.0, 0.0]);
    let v2 = b.add_vertex(def, 102, [0.0, 10.0, 0.0]);
    let e0 = b.add_edge(def, 200, v0, v1, DrawFlags::default(), None);
    let e1 = b.add_edge(def, 201, v1, v2, DrawFlags::default(), None);
    let e2 = b.add_edge(def, 202, v2, v0, DrawFlags::default(), None);
    let f_persp = b.add_face(
        def,
        300,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let f_sing = b.add_face(
        def,
        301,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [None, None],
        None,
    );
    let mut model = b.build();
    let persp = [1.0, 0.0, 0.02, 0.0, 1.0, 0.01, 2.0, -1.0, 1.0];
    let singular = [1.0, 2.0, 0.0, 2.0, 4.0, 0.0, 0.0, 0.0, 1.0];
    model.definitions[def.index()].uv_mappings.push(UvMapping {
        samples: vec![([0.0, 0.0, 0.0], [0.0, 0.0, 1.0])],
        matrix: Some(mat_3x3_into_4x4(persp)),
        plane_vec: None,
        source_tag: Some(0x2710),
    });
    model.definitions[def.index()].uv_mappings.push(UvMapping {
        samples: Vec::new(),
        matrix: Some(mat_3x3_into_4x4(singular)),
        plane_vec: None,
        source_tag: Some(0x2710),
    });
    model.definitions[def.index()].faces[f_persp.index()].front_uv =
        Some(crate::model::UvMappingIdx(0));
    model.definitions[def.index()].faces[f_sing.index()].front_uv =
        Some(crate::model::UvMappingIdx(1));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(losses.iter().any(|l| SkpLossCode::FaceUvMapping.matches(l)));
    assert!(losses
        .iter()
        .any(|l| SkpLossCode::FaceUvSingular.matches(l)));
    let ns = ir.native.namespace_any("skp").unwrap();
    let uv_records = ns.arenas().get("face_uv_mappings").unwrap();
    assert_eq!(uv_records.len(), 2);
    let persp_rec = uv_records
        .iter()
        .find(|r| r.identity().as_str().contains("e300"))
        .unwrap();
    let parsed: serde_json::Value =
        serde_json::from_str(persp_rec.stored_fields_json().unwrap()).unwrap();
    let mat_vals: [f64; 9] = parsed["matrix_3x3"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap())
        .collect::<Vec<_>>()
        .try_into()
        .unwrap();
    let (xr, yr) = face_uv_basis([0.0, 0.0, 1.0]);
    for (u, v) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
        let sx = u * 10.0;
        let sy = v * 10.0;
        let w = sx * persp[2] + sy * persp[5] + persp[8];
        let px = (sx * persp[0] + sy * persp[3] + persp[6]) / w;
        let py = (sx * persp[1] + sy * persp[4] + persp[7]) / w;
        let got = compute_face_uv([px, py, 0.0], xr, yr, Some(mat_vals), 10.0, 10.0).unwrap();
        assert!(approx(got[0], u) && approx(got[1], v));
    }

    // Over-budget native record omits only the oversized entry and preserves earlier ones.
    let mut tight = DecodePolicy::service();
    tight.limits.max_retained_bytes = 256;
    let arena2 = DecodeArena::new();
    let (ctx2, _) = DecodeContext::from_root_bytes(&[], &arena2, &tight).unwrap();
    let mut ir2 = CadIr::empty();
    let mut losses2 = Vec::new();
    super::apply(
        &ctx2,
        SkpCodec.native_token(),
        &model,
        &mut ir2,
        &mut losses2,
    )
    .unwrap();
    ctx2.finish_session().unwrap();
    assert!(losses2
        .iter()
        .any(|l| SkpLossCode::LooksRecordOverBudget.matches(l)));
    let uv_count = ir2
        .native
        .namespace_any("skp")
        .and_then(|n| n.arenas().get("face_uv_mappings"))
        .map_or(0, Vec::len);
    assert!(
        uv_count < 2,
        "expected tight budget to omit at least one record"
    );
}

#[test]
fn skips_tag_only_materials_and_suppresses_neutral_bound_losses() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let tag_mat = b.add_material(
        1,
        "Layer_Default",
        Rgba {
            r: 120,
            g: 130,
            b: 140,
            a: 255,
        },
    );
    let tag_user_mat = b.add_material(
        3,
        "UserTagOnly",
        Rgba {
            r: 40,
            g: 160,
            b: 80,
            a: 255,
        },
    );
    let user_mat = b.add_material(
        2,
        "Painted",
        Rgba {
            r: 200,
            g: 50,
            b: 50,
            a: 255,
        },
    );
    let layer = b.add_layer(10, "Default", true, None);
    let user_layer = b.add_layer(11, "UserTag", true, None);
    let def = b.add_definition(20, crate::model::DefinitionKind::Component, "Card");
    let v0 = b.add_vertex(def, 100, [0.0, 0.0, 0.0]);
    let v1 = b.add_vertex(def, 101, [1.0, 0.0, 0.0]);
    let v2 = b.add_vertex(def, 102, [0.0, 1.0, 0.0]);
    let e0 = b.add_edge(def, 200, v0, v1, DrawFlags::default(), Some(layer));
    let e1 = b.add_edge(def, 201, v1, v2, DrawFlags::default(), Some(layer));
    let e2 = b.add_edge(def, 202, v2, v0, DrawFlags::default(), Some(layer));
    b.add_face(
        def,
        300,
        [0.0, 0.0, 1.0, 0.0],
        &[&[(e0, false), (e1, false), (e2, false)]],
        [Some(user_mat), None],
        Some(layer),
    );
    let mut model = b.build();
    model.materials[tag_mat.index()].entity_owned = Some(true);
    model.materials[tag_user_mat.index()].entity_owned = Some(false);
    model.layers[layer.index()].material = Some(tag_mat);
    model.layers[user_layer.index()].material = Some(tag_user_mat);
    model.layers[layer.index()].color = Some(Rgba {
        r: 120,
        g: 130,
        b: 140,
        a: 255,
    });
    // Selected style defines only front face color; with root present, it binds neutrally.
    model.styles.push(Style {
        entity_id: 50,
        persistent_id: None,
        guid: None,
        name: "FrontOnly".to_owned(),
        description: String::new(),
        path: None,
        member_path: None,
        xml: None,
        properties: std::collections::BTreeMap::from([("2002".to_owned(), "-1".to_owned())]),
    });
    model.selected_style = Some(crate::model::StyleIdx(0));

    let mut ir = CadIr::empty();
    let root_id = ids::root_definition_id();
    ir.model
        .product_definitions
        .push(cadmpeg_ir::products::ProductDefinition::root(
            root_id,
            cadmpeg_ir::ExternalDocument::default(),
        ));
    // Simulate structure having already bound the tag colors on presentation_layers.
    let layer_id = cadmpeg_ir::ids::Identity::new("skp:tag:layer#t10").unwrap();
    ir.model
        .appearance_bindings
        .push(cadmpeg_ir::appearance::AppearanceBinding::new(
            ids::appearance_binding_id("layer", 0, 10, "color"),
            AppearanceTarget::Record {
                arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                id: layer_id,
            },
            ids::color_appearance_id([120, 130, 140, 255]),
        ));
    let user_layer_id = cadmpeg_ir::ids::Identity::new("skp:tag:layer#t11").unwrap();
    ir.model
        .appearance_bindings
        .push(cadmpeg_ir::appearance::AppearanceBinding::new(
            ids::appearance_binding_id("layer", 0, 11, "color"),
            AppearanceTarget::Record {
                arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                id: user_layer_id,
            },
            ids::color_appearance_id([40, 160, 80, 255]),
        ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(
        !ir.model
            .appearances
            .iter()
            .any(|a| a.name.as_deref() == Some("Layer_Default")),
        "tag-only material must not appear in model.appearances"
    );
    assert!(
        ir.model
            .appearances
            .iter()
            .any(|a| a.name.as_deref() == Some("UserTagOnly")),
        "user material with entity_owned=Some(false) must remain emitted even when only on a tag"
    );
    assert!(ir
        .model
        .appearances
        .iter()
        .any(|a| a.name.as_deref() == Some("Painted")));
    assert!(!losses
        .iter()
        .any(|l| SkpLossCode::TagColorNative.matches(l)));
    assert!(!losses
        .iter()
        .any(|l| SkpLossCode::StyleFaceColors.matches(l)));
}

#[test]
fn unreadable_pbr_base_color_factor_is_reported() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let mat_idx = b.add_material(
        42,
        "BadColor",
        Rgba {
            r: 120,
            g: 120,
            b: 120,
            a: 255,
        },
    );
    let mut model = b.build();
    let mat = &mut model.materials[mat_idx.index()];
    mat.pbr = Some(PbrProperties::default());
    mat.xml = Some(
        r#"<materialDocument xmlns:mat="http://example.invalid/mat"><mat:material name="BadColor" workflow="1"><mat:pbrMR><mat:baseColorFactor>999999999999</mat:baseColorFactor></mat:pbrMR></mat:material></materialDocument>"#
            .to_owned(),
    );

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(losses.iter().any(|l| {
        SkpLossCode::LooksRecordDamaged.matches(l)
            && l.message.contains("BadColor")
            && l.message.contains("999999999999")
    }));
}

#[test]
fn unreadable_pbr_xml_fields_without_pbr_struct_are_reported() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let mat_idx = b.add_material(
        43,
        "NoPbrStruct",
        Rgba {
            r: 100,
            g: 100,
            b: 100,
            a: 255,
        },
    );
    let mut model = b.build();
    let mat = &mut model.materials[mat_idx.index()];
    mat.pbr = None;
    mat.xml = Some(
        r#"<materialDocument xmlns:mat="http://example.invalid/mat"><mat:material name="NoPbrStruct" workflow="1"><mat:pbrMR xScale="bad" yScale="nan"><mat:baseColorFactor>nope</mat:baseColorFactor></mat:pbrMR></mat:material></materialDocument>"#
            .to_owned(),
    );

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(losses.iter().any(|l| {
        SkpLossCode::LooksRecordDamaged.matches(l)
            && l.message.contains("baseColorFactor")
            && l.message.contains("nope")
    }));
    assert!(losses.iter().any(|l| {
        SkpLossCode::LooksRecordDamaged.matches(l)
            && l.message.contains("xScale")
            && l.message.contains("yScale")
    }));
}

#[test]
fn empty_pbr_xml_attributes_and_base_color_factor_stay_silent() {
    let mut b = ModelBuilder::new(SkpFamily::Vff, "25.0.1");
    let mat_idx = b.add_material(
        44,
        "EmptyPbrXml",
        Rgba {
            r: 100,
            g: 100,
            b: 100,
            a: 255,
        },
    );
    let mut model = b.build();
    let mat = &mut model.materials[mat_idx.index()];
    mat.pbr = None;
    mat.xml = Some(
        r#"<materialDocument xmlns:mat="http://example.invalid/mat"><mat:material name="EmptyPbrXml" workflow="1"><mat:pbrMR xScale="" yScale="  "><mat:baseColorFactor/></mat:pbrMR></mat:material></materialDocument>"#
            .to_owned(),
    );

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    super::apply(&ctx, SkpCodec.native_token(), &model, &mut ir, &mut losses).unwrap();
    ctx.finish_session().unwrap();

    assert!(
        !losses
            .iter()
            .any(|l| SkpLossCode::LooksRecordDamaged.matches(l)),
        "{losses:?}"
    );
}
