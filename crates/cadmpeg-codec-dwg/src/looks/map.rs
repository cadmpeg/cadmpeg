// SPDX-License-Identifier: Apache-2.0
//! Mapping of `looks`-owned `.dwg` objects and `AcDb:Preview` image payloads
//! into neutral CADIR (`Appearance`, `AppearanceBinding`, `Asset`, `SavedView`,
//! wireframe quads and clips, and `dwg:*` native record arenas).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeSet, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    decompose_uv_linear, Appearance, AppearanceBinding, AppearanceTarget, TextureAssetId,
    TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{image_media_type, Asset, AssetContent};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{AppearanceId, BodyId, IdentityKey, ProductDefinitionId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::native::{push_json_str, NativeRecord, NativeToken};
use cadmpeg_ir::numeric::planar::product_corners;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{
    Body, BodyKind, Color, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::bits::DwgColor;
use crate::ids::{self, ObjectKey};
use crate::looks::palette::{
    aci_rgb, classify_color, direct_rgb, layer_lookup, resolve_entity_look, ColorSource,
    EntityLookInput, ResolvedLook,
};
use crate::looks::parse::{collect_dbcolors, LooksObject};
use crate::looks::types::{
    BackgroundObject, MaterialColor, MaterialMap, MaterialObject, RenderSettingsObject,
};
use crate::loss::DwgLossCode;
use crate::model::{DwgDatabase, LayerEntry, ObjectPayload, ObjectRecord};
use crate::record::CommonData;
use crate::space;

const CFB_MAGIC: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
/// Tolerance for orthogonality checks when decomposing 2D UV mapper matrices.
const UV_SHEAR_TOLERANCE: f64 = 1e-6;
/// Minimum vector magnitude considered non-degenerate when decomposing directions.
/// Maximum clip vertices echoed into native media metadata records.
// resource-cap: MAX_JSON_CLIP_VERTS = 1
const MAX_JSON_CLIP_VERTS: usize = 256;

fn finite_real(v: f64) -> Option<FiniteReal> {
    FiniteReal::new(v)
}

fn push_opt_str_field(json: &mut String, key: &str, value: &str) {
    if !value.is_empty() {
        json.push(',');
        push_json_str(json, key);
        json.push(':');
        push_json_str(json, value);
    }
}

fn push_f64_field(json: &mut String, key: &str, value: f64) {
    if value.is_finite() {
        json.push(',');
        push_json_str(json, key);
        json.push(':');
        push_fmt(json, format_args!("{value:.6}"));
    }
}

fn push_u32_field(json: &mut String, key: &str, value: u32) {
    json.push(',');
    push_json_str(json, key);
    json.push(':');
    json.push_str(&value.to_string());
}

fn push_bool_field(json: &mut String, key: &str, value: bool) {
    json.push(',');
    push_json_str(json, key);
    json.push(':');
    json.push_str(if value { "true" } else { "false" });
}

fn push_pt3_field(json: &mut String, key: &str, p: [f64; 3]) {
    if p.iter().all(|c| c.is_finite()) {
        json.push(',');
        push_json_str(json, key);
        push_fmt(json, format_args!(":[{:.6},{:.6},{:.6}]", p[0], p[1], p[2]));
    }
}

fn push_pt2_array_field(json: &mut String, key: &str, verts: &[[f64; 2]]) {
    if verts.is_empty() {
        return;
    }
    json.push(',');
    push_json_str(json, key);
    json.push_str(":[");
    for (i, p) in verts.iter().take(MAX_JSON_CLIP_VERTS).enumerate() {
        if i > 0 {
            json.push(',');
        }
        if p[0].is_finite() && p[1].is_finite() {
            push_fmt(json, format_args!("[{:.6},{:.6}]", p[0], p[1]));
        } else {
            json.push_str("[0.0,0.0]");
        }
    }
    json.push(']');
}

fn push_native_depth(
    ctx: &DecodeContext<'_>,
    kind: &str,
    key: ObjectKey,
    json: String,
    depth: usize,
    out: &mut Vec<NativeRecord>,
) -> Result<(), CodecError> {
    let id = ids::native_id(kind, key)
        .map_err(|err| CodecError::Malformed(format!("invalid native id ({kind}): {err}")))?;
    let identity = cadmpeg_ir::ids::Identity::try_from_str(id.as_str())
        .map_err(|err| CodecError::Malformed(format!("invalid identity ({kind}): {err}")))?;
    let nr = NativeRecord::from_canonical_identity(ctx, identity, json, depth)
        .map_err(|err| CodecError::Malformed(format!("native record ({kind}): {err}")))?;
    out.push(nr);
    Ok(())
}

fn resolve_material_color(mc: &MaterialColor) -> Option<Color> {
    if mc.flag == 1 {
        let b = mc.rgb.to_le_bytes();
        Some(Color::from_rgba8(b[2], b[1], b[0], 0xFF))
    } else {
        None
    }
}

fn build_texture_map(map: &MaterialMap) -> TextureMap2d {
    let u_col = [map.transform[0], map.transform[4]];
    let v_col = [map.transform[1], map.transform[5]];
    let ([su, sv], rot, _exact) = decompose_uv_linear(u_col, v_col, UV_SHEAR_TOLERANCE);
    TextureMap2d {
        uvw_source: Some(u32::from(map.projection)),
        u_offset: finite_real(map.transform[3]),
        v_offset: finite_real(map.transform[7]),
        u_scale: finite_real(su),
        v_scale: finite_real(sv),
        rotation: cadmpeg_ir::scalar::Angle::new(rot),
        repeat_u: Some(map.tiling != 0),
        repeat_v: Some(map.tiling != 0),
        ..TextureMap2d::new()
    }
}

fn push_material_texture(
    slot: &str,
    map: &MaterialMap,
    owner_key: ObjectKey,
    ord: u32,
    assets: &mut Vec<Asset>,
    textures: &mut Vec<TextureRef>,
) {
    let Some(filename) = map.filename.as_deref().filter(|s| !s.is_empty()) else {
        return;
    };
    let aid = ids::asset_id(&format!("mat-tex-{ord}"), owner_key);
    let media_type = image_media_type(filename).map(str::to_owned);
    if let Ok(asset) = Asset::try_new(
        aid.clone(),
        Some(filename.to_owned()),
        media_type,
        AssetContent::External {
            uri: NonBlankString::new(filename.to_owned())
                .unwrap_or_else(|| cadmpeg_core::nonblank_const!("external")),
        },
        None,
    ) {
        assets.push(asset);
        textures.push(TextureRef {
            paths: vec![filename.to_owned()],
            ..TextureRef::new(
                TextureAssetId::Asset(aid),
                slot.to_owned(),
                "dwg_material_map".to_owned(),
                build_texture_map(map),
            )
        });
    }
}

fn ensure_color_appearance(
    rgba: [u8; 4],
    seen: &mut HashSet<[u8; 4]>,
    appearances: &mut Vec<Appearance>,
) -> AppearanceId {
    let aid = ids::color_appearance_id(rgba);
    if seen.insert(rgba) {
        appearances.push(Appearance::of_color(
            aid.clone(),
            "dwg_resolved_color",
            Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]),
        ));
    }
    aid
}

fn resolve_common_look(
    db: &DwgDatabase,
    common: &CommonData,
    layers: &HashMap<u64, &LayerEntry>,
    dbcolors: &HashMap<u64, DwgColor>,
) -> Option<ResolvedLook> {
    let CommonData::Entity(ent) = common else {
        return None;
    };
    let layer = ent.layer.and_then(|h| layers.get(&h).copied());
    Some(resolve_entity_look(
        db,
        &EntityLookInput {
            color: &ent.color,
            color_book_handle: ent.color_book_handle,
            ltype_flags: ent.ltype_flags,
            ltype_handle: ent.ltype,
            linewt_code: ent.linewt,
            plotstyle_flags: ent.plotstyle_flags,
            plotstyle_handle: ent.plotstyle,
            material_flags: ent.material_flags,
            material_handle: ent.material,
            invisible: ent.invisible,
            layer,
        },
        None,
        dbcolors,
    ))
}

fn material_overrides_object_color(mat: &MaterialObject) -> bool {
    if mat.name.eq_ignore_ascii_case("Global")
        || mat.name.eq_ignore_ascii_case("ByLayer")
        || mat.name.eq_ignore_ascii_case("ByBlock")
    {
        return false;
    }
    if mat.diffuse.flag == 1 {
        return true;
    }
    [
        &mat.diffuse_map,
        &mat.specular_map,
        &mat.reflection_map,
        &mat.opacity_map,
        &mat.bump_map,
        &mat.refraction_map,
    ]
    .into_iter()
    .any(|m| m.filename.as_deref().is_some_and(|s| !s.is_empty()))
}

fn inherits_from_enclosing(
    ent: &crate::record::CommonEntityData,
    layer: Option<&LayerEntry>,
    owner_h: u64,
    def_index: &crate::owners::DefinitionIndex,
) -> bool {
    if !def_index.is_reusable_block_owner(owner_h) {
        return false;
    }
    match classify_color(&ent.color) {
        ColorSource::ByBlock => true,
        ColorSource::ByLayer => layer.is_some_and(|l| l.name == "0"),
        _ => false,
    }
}

#[derive(Clone, Copy)]
struct ClosedPolyWire<'a> {
    key: ObjectKey,
    ord: u32,
    corners: &'a [[f64; 3]],
    unit_scale: f64,
    label: &'a str,
    look: Option<&'a ResolvedLook>,
    owner_def: &'a ProductDefinitionId,
}

fn push_closed_poly_wire(spec: ClosedPolyWire<'_>, ir: &mut CadIr) -> Option<BodyId> {
    let ClosedPolyWire {
        key,
        ord,
        corners,
        unit_scale,
        label,
        look,
        owner_def,
    } = spec;
    if corners.len() < 2 {
        return None;
    }
    let cap = corners.len().checked_add(1)?;
    let mut pts = Vec::with_capacity(cap);
    for c in corners {
        if !c.iter().all(|v| v.is_finite()) {
            return None;
        }
        pts.push(Point3::new(
            c[0] * unit_scale,
            c[1] * unit_scale,
            c[2] * unit_scale,
        ));
    }
    pts.push(pts[0]);
    let (first, rest) = pts.split_first()?;
    let mut members = NonEmptyMembers::one(*first);
    for p in rest {
        members.push(*p);
    }
    let poly =
        PolylineCurve::new(PolylineSamples::Unparameterized { points: members }, 0.0).ok()?;
    let cid = ids::curve_id(key, ord);
    let eid = ids::edge_id(key, ord);
    let sid = ids::shell_id(key, ord);
    let rid = ids::region_id(key, ord);
    let bid = if ord == 0 {
        ids::body_id(key)
    } else {
        BodyId::compose(
            &cadmpeg_ir::identity_namespace!("dwg", "media-clip", "body"),
            IdentityKey::encode_key_text(&format!("{}-c{ord}", key.token())),
        )
    };
    let pt_id = ids::point_id(key, ord);
    let vid = ids::vertex_id(key, ord);
    let fp = FinitePoint3::new(*first)?;
    let carrier = EdgeCarrier::new(Some(cid.clone()), None).ok()?;
    ir.geometry.points.push(Point::new(pt_id.clone(), fp, None));
    ir.geometry.vertices.push(Vertex::new(vid.clone(), pt_id));
    ir.geometry.curves.push(Curve::new(
        cid,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(poly)),
    ));
    ir.geometry.edges.push(Edge {
        ends: Some(EdgeEnds {
            start: vid.clone(),
            end: vid,
        }),
        ..Edge::new(eid.clone(), carrier)
    });
    ir.geometry
        .shells
        .push(Shell::with_wire_edge(sid.clone(), rid.clone(), eid));
    ir.geometry
        .regions
        .push(Region::new(rid, bid.clone(), vec![sid]));
    ir.geometry.bodies.push(Body {
        name: Some(label.to_owned()),
        color: look.map(|l| l.color),
        visible: look.map(|l| !l.hidden),
        ..Body::new(bid.clone(), BodyKind::Wire)
    });
    if let Some(def) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|d| d.id == *owner_def)
    {
        def.bodies.push(bid.clone());
    }
    Some(bid)
}

fn underlay_local_to_wcs(
    p: [f64; 2],
    ins_pt: [f64; 3],
    extrusion: [f64; 3],
    angle: f64,
    scale: [f64; 3],
) -> [f64; 3] {
    let (ax, ay, az) = space::arbitrary_axis_frame(extrusion);
    let sx = p[0] * scale[0];
    let sy = p[1] * scale[1];
    let (s, c) = (libm::sin(angle), libm::cos(angle));
    let rx = sx * c - sy * s;
    let ry = sx * s + sy * c;
    [
        ins_pt[0] + rx * ax[0] + ry * ay[0] + 0.0 * az[0],
        ins_pt[1] + rx * ax[1] + ry * ay[1] + 0.0 * az[1],
        ins_pt[2] + rx * ax[2] + ry * ay[2] + 0.0 * az[2],
    ]
}

fn expand_clip_2d(verts: &[[f64; 2]], is_rect: bool) -> Vec<[f64; 2]> {
    if is_rect && verts.len() == 2 {
        let [x0, y0] = verts[0];
        let [x1, y1] = verts[1];
        product_corners([x0, x1], [y0, y1])
            .map(<[f64; 2]>::from)
            .to_vec()
    } else {
        verts.to_vec()
    }
}

fn state_material_colors(app: &mut Appearance, mat: &MaterialObject) {
    app.base_color = resolve_material_color(&mat.diffuse);
    for (channel, color) in [("ambient", &mat.ambient), ("specular", &mat.specular)] {
        if let Some(Color { r, g, b, a }) = resolve_material_color(color) {
            // discarded-value: channel names are non-blank constants and Color components are finite.
            let _ = Appearance::set_channel(
                &mut app.properties,
                channel,
                &[Some(r.get()), Some(g.get()), Some(b.get()), Some(a.get())],
            );
        }
    }
}

/// Executes the `looks` mapping pass across `db` and optional `AcDb:Preview`
/// image bytes (skipping duplicates owned by `structure` and `curves`).
pub(crate) fn apply(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    db: &DwgDatabase,
    preview_image: Option<(&str, &str, &[u8])>,
    display_only: &BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (_units, _unit_sys, unit_scale, _unstated) = db.resolved_units();
    let def_index = crate::owners::DefinitionIndex::build(db, display_only);
    let layers = layer_lookup(db);
    let dbcolors: HashMap<u64, DwgColor> = collect_dbcolors(&db.objects).into_iter().collect();

    if let Some((name, media_type, bytes)) = preview_image {
        let aid = ids::asset_id("preview", ObjectKey::Handle(0));
        if let Some(asset) = Asset::embed(
            ctx,
            "dwg preview image",
            aid,
            Some(name),
            Some(media_type),
            bytes,
        )? {
            ir.model.assets.push(asset);
        }
    }

    let mut style_records = Vec::new();
    let mut light_records = Vec::new();
    let mut render_records = Vec::new();
    let mut ltype_records = Vec::new();
    let mut media_records = Vec::new();
    let mut external_pointclouds = 0_usize;
    let mut unresolved_color_books: BTreeSet<u64> = BTreeSet::new();
    let mut camera_views = BTreeSet::new();

    // First pass: collect CAMERA view handles.
    for rec in &db.objects {
        if let ObjectPayload::Slice(payload) = &rec.payload {
            if let Some(LooksObject::Camera(cam)) = payload.downcast_ref::<LooksObject>() {
                if let Some(vh) = cam.view_handle {
                    camera_views.insert(vh);
                }
            }
        }
    }

    for rec in &db.objects {
        if let Some(owner) = rec.common.owner() {
            if display_only.contains(&owner) {
                continue;
            }
        }
        match &rec.payload {
            ObjectPayload::Ltype(lt) => {
                let mut depth = 1_usize;
                let mut json = format!("{{\"kind\":\"ltype\",\"handle\":\"{:x}\"", rec.handle);
                push_opt_str_field(&mut json, "name", &lt.name);
                push_opt_str_field(&mut json, "description", &lt.description);
                push_f64_field(&mut json, "pattern_len", lt.pattern_len);
                push_u32_field(&mut json, "alignment", u32::from(lt.alignment));
                if !lt.dashes.is_empty() {
                    depth = 3;
                    json.push_str(",\"dashes\":[");
                    for (i, d) in lt.dashes.iter().enumerate() {
                        if i > 0 {
                            json.push(',');
                        }
                        json.push_str("{\"length\":");
                        push_fmt(
                            &mut json,
                            format_args!(
                                "{:.6}",
                                if d.length.is_finite() { d.length } else { 0.0 }
                            ),
                        );
                        json.push_str(",\"shape_code\":");
                        json.push_str(&d.complex_shapecode.to_string());
                        json.push_str(",\"shape_flag\":");
                        json.push_str(&d.shape_flag.to_string());
                        push_f64_field(&mut json, "x_offset", d.x_offset);
                        push_f64_field(&mut json, "y_offset", d.y_offset);
                        push_f64_field(&mut json, "scale", d.scale);
                        push_f64_field(&mut json, "rotation", d.rotation);
                        if let Some(sh) = d.style_handle {
                            push_fmt(&mut json, format_args!(",\"style_handle\":\"{sh:x}\""));
                        }
                        if let Some(txt) = &d.text {
                            push_opt_str_field(&mut json, "text", txt);
                        }
                        json.push('}');
                    }
                    json.push(']');
                }
                json.push('}');
                push_native_depth(ctx, "ltype", rec.key, json, depth, &mut ltype_records)?;
            }
            ObjectPayload::View(_) | ObjectPayload::Ucs(_) => {
                // SavedView and UCS native records are owned by `structure::layouts`.
            }
            ObjectPayload::Slice(payload) => {
                let Some(obj) = payload.downcast_ref::<LooksObject>() else {
                    continue;
                };
                match obj {
                    LooksObject::Material(mat) => {
                        let mut app = Appearance::new(ids::appearance_id(rec.key));
                        app.name = (!mat.name.is_empty()).then(|| mat.name.clone());
                        app.schema = Some("dwg_material".to_owned());
                        state_material_colors(&mut app, mat);
                        if let Some(v) = finite_real(mat.opacity_percent) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("opacity"), v);
                        }
                        if let Some(v) = finite_real(mat.specular_gloss_factor) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("specular_gloss"), v);
                        }
                        if let Some(v) = finite_real(mat.refraction_index) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("refraction_index"), v);
                        }
                        if let Some(v) = mat.translucence.and_then(finite_real) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("translucence"), v);
                        }
                        if let Some(v) = mat.self_illumination.and_then(finite_real) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("self_illumination"), v);
                        }
                        if let Some(v) = mat.reflectivity.and_then(finite_real) {
                            app.properties
                                .insert(cadmpeg_core::nonblank_const!("reflectivity"), v);
                        }
                        for (ord, (slot, map)) in [
                            ("diffuse", &mat.diffuse_map),
                            ("specular", &mat.specular_map),
                            ("reflection", &mat.reflection_map),
                            ("opacity", &mat.opacity_map),
                            ("bump", &mat.bump_map),
                            ("refraction", &mat.refraction_map),
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let ord_u32 = u32::try_from(ord).unwrap_or(0);
                            push_material_texture(
                                slot,
                                map,
                                rec.key,
                                ord_u32,
                                &mut ir.model.assets,
                                &mut app.textures,
                            );
                        }
                        ir.model.appearances.push(app);
                    }
                    LooksObject::VisualStyle(vs) => {
                        let mut json = format!(
                            "{{\"kind\":\"visualstyle\",\"handle\":\"{:x}\",\"style_type\":{},\"lighting_model\":{},\"lighting_quality\":{},\"color_mode\":{},\"face_modifier\":{},\"edge_model\":{},\"edge_style\":{},\"edge_width\":{},\"edge_overhang\":{},\"edge_jitter\":{},\"edge_silhouette_width\":{},\"edge_isolines\":{},\"display_settings\":{},\"shadow_type\":{},\"internal_only\":{}",
                            rec.handle,
                            vs.style_type,
                            vs.face_lighting_model,
                            vs.face_lighting_quality,
                            vs.face_color_mode,
                            vs.face_modifier,
                            vs.edge_model,
                            vs.edge_style,
                            vs.edge_width,
                            vs.edge_overhang,
                            vs.edge_jitter,
                            vs.edge_silhouette_width,
                            vs.edge_isolines,
                            vs.display_settings,
                            vs.display_shadow_type,
                            if vs.internal_only { "true" } else { "false" }
                        );
                        push_opt_str_field(&mut json, "description", &vs.description);
                        push_f64_field(&mut json, "face_opacity", vs.face_opacity);
                        push_f64_field(&mut json, "face_specular", vs.face_specular);
                        push_f64_field(&mut json, "edge_opacity", vs.edge_opacity);
                        push_f64_field(&mut json, "brightness", vs.display_brightness);
                        if let Some(s) = &vs.strokes {
                            push_opt_str_field(&mut json, "strokes", s);
                        }
                        json.push('}');
                        push_native_depth(
                            ctx,
                            "visualstyle",
                            rec.key,
                            json,
                            1,
                            &mut style_records,
                        )?;
                    }
                    LooksObject::DbColor(dbc) => {
                        let rgb =
                            direct_rgb(&dbc.color, None, &dbcolors).unwrap_or_else(|| aci_rgb(7));
                        let mut app = Appearance::of_color(
                            ids::appearance_id(rec.key),
                            "dwg_color_book",
                            Color::from_rgba8(rgb[0], rgb[1], rgb[2], 0xFF),
                        );
                        app.name.clone_from(&dbc.color.name);
                        app.library_id.clone_from(&dbc.color.book_name);
                        ir.model.appearances.push(app);
                    }
                    LooksObject::Light(light) => {
                        let mut json = format!(
                            "{{\"kind\":\"light\",\"handle\":\"{:x}\",\"light_type\":{},\"on\":{},\"cast_shadows\":{}",
                            rec.handle,
                            light.light_type,
                            if (light.flags & crate::looks::types::LIGHT_FLAG_STATUS) != 0 {
                                "true"
                            } else {
                                "false"
                            },
                            if (light.flags & crate::looks::types::LIGHT_FLAG_CAST_SHADOWS) != 0 {
                                "true"
                            } else {
                                "false"
                            }
                        );
                        push_opt_str_field(&mut json, "name", &light.name);
                        push_f64_field(&mut json, "intensity", light.intensity);
                        push_pt3_field(&mut json, "position", light.position);
                        push_pt3_field(&mut json, "target", light.target);
                        push_u32_field(&mut json, "attenuation_type", light.attenuation_type);
                        push_f64_field(&mut json, "hotspot_angle", light.hotspot_angle);
                        push_f64_field(&mut json, "falloff_angle", light.falloff_angle);
                        if let Some(pi) = light.physical_intensity {
                            push_f64_field(&mut json, "physical_intensity", pi);
                        }
                        if let Some(ct) = light.lamp_color_temp {
                            push_f64_field(&mut json, "lamp_color_temp", ct);
                        }
                        if let Some(wf) = &light.web_file {
                            push_opt_str_field(&mut json, "web_file", wf);
                        }
                        json.push('}');
                        push_native_depth(ctx, "light", rec.key, json, 2, &mut light_records)?;
                    }
                    LooksObject::LightList(ll) => {
                        let json = format!(
                            "{{\"kind\":\"lightlist\",\"handle\":\"{:x}\",\"count\":{}}}",
                            rec.handle,
                            ll.lights.len()
                        );
                        push_native_depth(ctx, "lightlist", rec.key, json, 1, &mut light_records)?;
                    }
                    LooksObject::Sun(sun) => {
                        let mut json = format!(
                            "{{\"kind\":\"sun\",\"handle\":\"{:x}\",\"on\":{},\"has_shadow\":{},\"is_dst\":{},\"julian_day\":{},\"msecs\":{},\"shadow_type\":{},\"shadow_map_size\":{},\"shadow_softness\":{}",
                            rec.handle,
                            if sun.is_on { "true" } else { "false" },
                            if sun.has_shadow { "true" } else { "false" },
                            if sun.is_dst { "true" } else { "false" },
                            sun.julian_day,
                            sun.msecs,
                            sun.shadow_type,
                            sun.shadow_map_size,
                            sun.shadow_softness
                        );
                        push_f64_field(&mut json, "intensity", sun.intensity);
                        json.push('}');
                        push_native_depth(ctx, "sun", rec.key, json, 1, &mut light_records)?;
                    }
                    LooksObject::SunStudy {
                        setup_name,
                        description,
                        output_type,
                        date_count,
                        hour_count,
                        ..
                    } => {
                        let mut json = format!(
                            "{{\"kind\":\"sunstudy\",\"handle\":\"{:x}\",\"output_type\":{},\"dates\":{},\"hours\":{}",
                            rec.handle, output_type, date_count, hour_count
                        );
                        push_opt_str_field(&mut json, "name", setup_name);
                        push_opt_str_field(&mut json, "description", description);
                        json.push('}');
                        push_native_depth(ctx, "sunstudy", rec.key, json, 1, &mut light_records)?;
                    }
                    LooksObject::RenderSettings(rs) => {
                        let mut json = String::with_capacity(192);
                        match rs.as_ref() {
                            RenderSettingsObject::Basic {
                                common,
                                is_predefined,
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"rendersettings\",\"engine\":\"basic\",\"handle\":\"{:x}\"",
                                    rec.handle
                                ));
                                push_opt_str_field(&mut json, "name", &common.name);
                                push_opt_str_field(&mut json, "description", &common.description);
                                push_bool_field(
                                    &mut json,
                                    "materials",
                                    (common.flags & crate::looks::types::RS_FLAG_MATERIALS_ENABLED)
                                        != 0,
                                );
                                push_bool_field(
                                    &mut json,
                                    "shadows",
                                    (common.flags & crate::looks::types::RS_FLAG_SHADOWS_ENABLED)
                                        != 0,
                                );
                                if let Some(ip) = is_predefined {
                                    push_bool_field(&mut json, "predefined", *ip);
                                }
                            }
                            RenderSettingsObject::MentalRay {
                                common,
                                sampling_min,
                                sampling_max,
                                tile_size,
                                memory_limit,
                                energy_multiplier,
                                ..
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"rendersettings\",\"engine\":\"mentalray\",\"handle\":\"{:x}\"",
                                    rec.handle
                                ));
                                push_opt_str_field(&mut json, "name", &common.name);
                                push_u32_field(&mut json, "sampling_min", *sampling_min);
                                push_u32_field(&mut json, "sampling_max", *sampling_max);
                                push_u32_field(&mut json, "tile_size", *tile_size);
                                push_u32_field(&mut json, "memory_limit", *memory_limit);
                                push_f64_field(&mut json, "energy_multiplier", *energy_multiplier);
                            }
                            RenderSettingsObject::RapidRt {
                                common,
                                render_target,
                                render_level,
                                render_time,
                                lighting_model,
                                is_predefined,
                                ..
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"rendersettings\",\"engine\":\"rapidrt\",\"handle\":\"{:x}\"",
                                    rec.handle
                                ));
                                push_opt_str_field(&mut json, "name", &common.name);
                                push_u32_field(&mut json, "render_target", *render_target);
                                push_u32_field(&mut json, "render_level", *render_level);
                                push_u32_field(&mut json, "render_time", *render_time);
                                push_u32_field(&mut json, "lighting_model", *lighting_model);
                                push_bool_field(&mut json, "predefined", *is_predefined);
                            }
                        }
                        json.push('}');
                        push_native_depth(
                            ctx,
                            "rendersettings",
                            rec.key,
                            json,
                            1,
                            &mut render_records,
                        )?;
                    }
                    LooksObject::RenderEnvironment(re) => {
                        let mut json = format!(
                            "{{\"kind\":\"renderenvironment\",\"handle\":\"{:x}\",\"fog\":{},\"fog_bg\":{},\"fog_rgb\":[{},{},{}]",
                            rec.handle,
                            if re.fog_enabled { "true" } else { "false" },
                            if re.fog_background_enabled { "true" } else { "false" },
                            re.fog_color_rgb[0],
                            re.fog_color_rgb[1],
                            re.fog_color_rgb[2]
                        );
                        push_f64_field(&mut json, "density_near", re.fog_density_near);
                        push_f64_field(&mut json, "density_far", re.fog_density_far);
                        push_f64_field(&mut json, "distance_near", re.fog_distance_near);
                        push_f64_field(&mut json, "distance_far", re.fog_distance_far);
                        push_opt_str_field(&mut json, "image", &re.environ_image_filename);
                        json.push('}');
                        push_native_depth(ctx, "renderenv", rec.key, json, 2, &mut render_records)?;
                    }
                    LooksObject::RenderGlobal(rg) => {
                        let mut json = format!(
                            "{{\"kind\":\"renderglobal\",\"handle\":\"{:x}\",\"procedure\":{},\"destination\":{},\"width\":{},\"height\":{}",
                            rec.handle, rg.procedure, rg.destination, rg.image_width, rg.image_height
                        );
                        push_opt_str_field(&mut json, "save_filename", &rg.save_filename);
                        json.push('}');
                        push_native_depth(
                            ctx,
                            "renderglobal",
                            rec.key,
                            json,
                            1,
                            &mut render_records,
                        )?;
                    }
                    LooksObject::RenderEntry(re) => {
                        let mut json = format!(
                            "{{\"kind\":\"renderentry\",\"handle\":\"{:x}\",\"dx\":{},\"dy\":{},\"materials\":{},\"lights\":{},\"triangles\":{}",
                            rec.handle,
                            re.dimension_x,
                            re.dimension_y,
                            re.material_count,
                            re.light_count,
                            re.triangle_count
                        );
                        push_opt_str_field(&mut json, "preset", &re.preset_name);
                        push_opt_str_field(&mut json, "view", &re.view_name);
                        push_f64_field(&mut json, "render_time", re.render_time);
                        json.push('}');
                        push_native_depth(
                            ctx,
                            "renderentry",
                            rec.key,
                            json,
                            1,
                            &mut render_records,
                        )?;
                    }
                    LooksObject::Background(bg) => {
                        let mut json = String::with_capacity(128);
                        match bg.as_ref() {
                            BackgroundObject::Solid { color, .. } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"solid\",\"handle\":\"{:x}\",\"color\":{color}}}",
                                    rec.handle
                                ));
                            }
                            BackgroundObject::Gradient {
                                color_top,
                                color_middle,
                                color_bottom,
                                horizon,
                                height,
                                rotation,
                                ..
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"gradient\",\"handle\":\"{:x}\",\"top\":{color_top},\"mid\":{color_middle},\"bottom\":{color_bottom}",
                                    rec.handle
                                ));
                                push_f64_field(&mut json, "horizon", *horizon);
                                push_f64_field(&mut json, "height", *height);
                                push_f64_field(&mut json, "rotation", *rotation);
                                json.push('}');
                            }
                            BackgroundObject::Image {
                                filename,
                                fit_to_screen,
                                maintain_aspect_ratio,
                                use_tiling,
                                ..
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"image\",\"handle\":\"{:x}\",\"fit\":{},\"aspect\":{},\"tile\":{}",
                                    rec.handle,
                                    if *fit_to_screen { "true" } else { "false" },
                                    if *maintain_aspect_ratio { "true" } else { "false" },
                                    if *use_tiling { "true" } else { "false" }
                                ));
                                push_opt_str_field(&mut json, "filename", filename);
                                json.push('}');
                            }
                            BackgroundObject::GroundPlane { colors, .. } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"ground_plane\",\"handle\":\"{:x}\",\"colors\":[{},{},{},{},{},{}]}}",
                                    rec.handle,
                                    colors[0],
                                    colors[1],
                                    colors[2],
                                    colors[3],
                                    colors[4],
                                    colors[5]
                                ));
                            }
                            BackgroundObject::Skylight { sun_handle, .. } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"skylight\",\"handle\":\"{:x}\"",
                                    rec.handle
                                ));
                                if let Some(sh) = sun_handle {
                                    push_fmt(&mut json, format_args!(",\"sun_handle\":\"{sh:x}\""));
                                }
                                json.push('}');
                            }
                            BackgroundObject::Ibl {
                                enable,
                                name,
                                rotation,
                                display_image,
                                ..
                            } => {
                                push_fmt(&mut json, format_args!(
                                    "{{\"kind\":\"background\",\"bg_type\":\"ibl\",\"handle\":\"{:x}\",\"enable\":{},\"display_image\":{}",
                                    rec.handle,
                                    if *enable { "true" } else { "false" },
                                    if *display_image { "true" } else { "false" }
                                ));
                                push_opt_str_field(&mut json, "name", name);
                                push_f64_field(&mut json, "rotation", *rotation);
                                json.push('}');
                            }
                        }
                        let depth = if matches!(bg.as_ref(), BackgroundObject::GroundPlane { .. }) {
                            2
                        } else {
                            1
                        };
                        push_native_depth(
                            ctx,
                            "background",
                            rec.key,
                            json,
                            depth,
                            &mut render_records,
                        )?;
                    }
                    LooksObject::ImageDef(def) => {
                        if !def.file_path.is_empty() {
                            let aid = ids::asset_id("image", rec.key);
                            if let Ok(asset) = Asset::try_new(
                                aid,
                                Some(def.file_path.clone()),
                                image_media_type(&def.file_path).map(str::to_owned),
                                AssetContent::External {
                                    uri: NonBlankString::new(def.file_path.clone()).unwrap_or_else(
                                        || cadmpeg_core::nonblank_const!("external"),
                                    ),
                                },
                                None,
                            ) {
                                ir.model.assets.push(asset);
                            }
                        }
                    }
                    LooksObject::UnderlayDef(def) => {
                        if !def.filename.is_empty() {
                            let aid = ids::asset_id(def.kind.label(), rec.key);
                            if let Ok(asset) = Asset::try_new(
                                aid,
                                (!def.name.is_empty()).then(|| def.name.clone()),
                                Some(def.kind.media_type().to_owned()),
                                AssetContent::External {
                                    uri: NonBlankString::new(def.filename.clone()).unwrap_or_else(
                                        || cadmpeg_core::nonblank_const!("external"),
                                    ),
                                },
                                None,
                            ) {
                                ir.model.assets.push(asset);
                            }
                        }
                    }
                    LooksObject::RasterImage(img) => {
                        if img.is_wipeout {
                            // WIPEOUT bodies are owned by `entities::curves`.
                            continue;
                        }
                        let look = resolve_common_look(db, &rec.common, &layers, &dbcolors);
                        if look.as_ref().is_some_and(|l| l.color_book_unresolved) {
                            unresolved_color_books.insert(rec.handle);
                        }
                        let owner_def = def_index.owner_def_for_record(rec);
                        let lbl = "IMAGE";
                        let w = img.image_size[0];
                        let h = img.image_size[1];
                        if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 {
                            let p0 = img.origin;
                            let p1 = [
                                p0[0] + img.uvec[0] * w,
                                p0[1] + img.uvec[1] * w,
                                p0[2] + img.uvec[2] * w,
                            ];
                            let p2 = [
                                p1[0] + img.vvec[0] * h,
                                p1[1] + img.vvec[1] * h,
                                p1[2] + img.vvec[2] * h,
                            ];
                            let p3 = [
                                p0[0] + img.vvec[0] * h,
                                p0[1] + img.vvec[1] * h,
                                p0[2] + img.vvec[2] * h,
                            ];
                            push_closed_poly_wire(
                                ClosedPolyWire {
                                    key: rec.key,
                                    ord: 0,
                                    corners: &[p0, p1, p2, p3],
                                    unit_scale,
                                    label: lbl,
                                    look: look.as_ref(),
                                    owner_def: &owner_def,
                                },
                                ir,
                            );
                        }
                        if img.clipping && !img.clip_verts.is_empty() {
                            let expanded =
                                expand_clip_2d(&img.clip_verts, img.clip_boundary_type == 1);
                            let clip_3d: Vec<[f64; 3]> = expanded
                                .iter()
                                .map(|&[px, py]| {
                                    let vy = h - py;
                                    [
                                        img.origin[0] + px * img.uvec[0] + vy * img.vvec[0],
                                        img.origin[1] + px * img.uvec[1] + vy * img.vvec[1],
                                        img.origin[2] + px * img.uvec[2] + vy * img.vvec[2],
                                    ]
                                })
                                .collect();
                            push_closed_poly_wire(
                                ClosedPolyWire {
                                    key: rec.key,
                                    ord: 1,
                                    corners: &clip_3d,
                                    unit_scale,
                                    label: "IMAGE_CLIP",
                                    look: look.as_ref(),
                                    owner_def: &owner_def,
                                },
                                ir,
                            );
                        }
                        let mut json = format!(
                            "{{\"kind\":\"image\",\"handle\":\"{:x}\",\"display_props\":{},\"clipping\":{},\"brightness\":{},\"contrast\":{},\"fade\":{}",
                            rec.handle,
                            img.display_props,
                            if img.clipping { "true" } else { "false" },
                            img.brightness,
                            img.contrast,
                            img.fade
                        );
                        push_pt3_field(&mut json, "origin", img.origin);
                        if let Some(dh) = img.imagedef_handle {
                            push_fmt(&mut json, format_args!(",\"def_handle\":\"{dh:x}\""));
                        }
                        push_pt2_array_field(&mut json, "clip_verts", &img.clip_verts);
                        json.push('}');
                        let depth = if img.clip_verts.is_empty() { 2 } else { 3 };
                        push_native_depth(ctx, "image", rec.key, json, depth, &mut media_records)?;
                    }
                    LooksObject::Underlay(ul) => {
                        let look = resolve_common_look(db, &rec.common, &layers, &dbcolors);
                        if look.as_ref().is_some_and(|l| l.color_book_unresolved) {
                            unresolved_color_books.insert(rec.handle);
                        }
                        let owner_def = def_index.owner_def_for_record(rec);
                        if ul.clip_verts.len() >= 2 {
                            let expanded = expand_clip_2d(&ul.clip_verts, ul.clip_verts.len() == 2);
                            let world_pts: Vec<[f64; 3]> = expanded
                                .iter()
                                .map(|&p| {
                                    underlay_local_to_wcs(
                                        p,
                                        ul.ins_pt,
                                        ul.extrusion,
                                        ul.angle,
                                        ul.scale,
                                    )
                                })
                                .collect();
                            push_closed_poly_wire(
                                ClosedPolyWire {
                                    key: rec.key,
                                    ord: 0,
                                    corners: &world_pts,
                                    unit_scale,
                                    label: ul.kind.label(),
                                    look: look.as_ref(),
                                    owner_def: &owner_def,
                                },
                                ir,
                            );
                        }
                        let mut json = format!(
                            "{{\"kind\":\"{}_underlay\",\"handle\":\"{:x}\",\"flag\":{},\"contrast\":{},\"fade\":{}",
                            ul.kind.label(),
                            rec.handle,
                            ul.flag,
                            ul.contrast,
                            ul.fade
                        );
                        push_pt3_field(&mut json, "ins_pt", ul.ins_pt);
                        push_pt3_field(&mut json, "scale", ul.scale);
                        push_f64_field(&mut json, "angle", ul.angle);
                        if let Some(dh) = ul.definition_handle {
                            push_fmt(&mut json, format_args!(",\"def_handle\":\"{dh:x}\""));
                        }
                        push_pt2_array_field(&mut json, "clip_verts", &ul.clip_verts);
                        json.push('}');
                        let depth = if ul.clip_verts.is_empty() { 2 } else { 3 };
                        push_native_depth(
                            ctx,
                            "underlay",
                            rec.key,
                            json,
                            depth,
                            &mut media_records,
                        )?;
                    }
                    LooksObject::Ole(ole) => {
                        let look = resolve_common_look(db, &rec.common, &layers, &dbcolors);
                        if look.as_ref().is_some_and(|l| l.color_book_unresolved) {
                            unresolved_color_books.insert(rec.handle);
                        }
                        if !ole.payload.is_empty() {
                            let media_type = if ole.payload.starts_with(&CFB_MAGIC) {
                                "application/x-ole-storage"
                            } else {
                                "application/octet-stream"
                            };
                            let aid = ids::asset_id("ole", rec.key);
                            if let Some(asset) = Asset::embed(
                                ctx,
                                "dwg ole payload",
                                aid,
                                Some(if ole.is_ole2 { "OLE2" } else { "OLE" }),
                                Some(media_type),
                                &ole.payload,
                            )? {
                                ir.model.assets.push(asset);
                            }
                        }
                        if let Some(corners) = ole.corners {
                            let owner_def = def_index.owner_def_for_record(rec);
                            push_closed_poly_wire(
                                ClosedPolyWire {
                                    key: rec.key,
                                    ord: 0,
                                    corners: &corners,
                                    unit_scale,
                                    label: "OLE2FRAME",
                                    look: look.as_ref(),
                                    owner_def: &owner_def,
                                },
                                ir,
                            );
                        }
                    }
                    LooksObject::PointCloud(pc) => {
                        external_pointclouds =
                            external_pointclouds.checked_add(1).ok_or_else(|| {
                                CodecError::Malformed("point cloud count overflow".to_owned())
                            })?;
                        let mut json = format!(
                            "{{\"kind\":\"pointcloud\",\"ex\":{},\"handle\":\"{:x}\",\"points\":{}",
                            if pc.is_ex { "true" } else { "false" },
                            rec.handle,
                            pc.num_points
                        );
                        push_pt3_field(&mut json, "origin", pc.origin);
                        push_pt3_field(&mut json, "extents_min", pc.extents_min);
                        push_pt3_field(&mut json, "extents_max", pc.extents_max);
                        if let Some(nm) = &pc.name {
                            push_opt_str_field(&mut json, "name", nm);
                        }
                        if let Some(sf) = &pc.saved_filename {
                            push_opt_str_field(&mut json, "saved_filename", sf);
                        }
                        if let Some(dh) = pc.def_handle {
                            push_fmt(&mut json, format_args!(",\"def_handle\":\"{dh:x}\""));
                        }
                        json.push('}');
                        push_native_depth(ctx, "pointcloud", rec.key, json, 2, &mut media_records)?;
                    }
                    LooksObject::PointCloudDef(def) => {
                        if !def.source_filename.is_empty() {
                            let aid = ids::asset_id("pointcloud", rec.key);
                            if let Ok(asset) = Asset::try_new(
                                aid,
                                Some(def.source_filename.clone()),
                                None,
                                AssetContent::External {
                                    uri: NonBlankString::new(def.source_filename.clone())
                                        .unwrap_or_else(|| {
                                            cadmpeg_core::nonblank_const!("external")
                                        }),
                                },
                                None,
                            ) {
                                ir.model.assets.push(asset);
                            }
                        }
                    }
                    LooksObject::Shape(sh) => {
                        let mut json = format!(
                            "{{\"kind\":\"shape\",\"handle\":\"{:x}\",\"style_id\":{}",
                            rec.handle, sh.style_id
                        );
                        push_pt3_field(&mut json, "ins_pt", sh.ins_pt);
                        push_f64_field(&mut json, "scale", sh.scale);
                        push_f64_field(&mut json, "rotation", sh.rotation);
                        if let Some(shdl) = sh.style_handle {
                            push_fmt(&mut json, format_args!(",\"style_handle\":\"{shdl:x}\""));
                        }
                        json.push('}');
                        push_native_depth(ctx, "shape", rec.key, json, 2, &mut media_records)?;
                    }
                    LooksObject::RasterVariables(rv) => {
                        let json = format!(
                            "{{\"kind\":\"rastervariables\",\"handle\":\"{:x}\",\"frame\":{},\"quality\":{},\"units\":{}}}",
                            rec.handle, rv.display_frame, rv.display_quality, rv.units
                        );
                        push_native_depth(ctx, "rastervars", rec.key, json, 1, &mut media_records)?;
                    }
                    LooksObject::WipeoutVariables(wv) => {
                        let json = format!(
                            "{{\"kind\":\"wipeoutvariables\",\"handle\":\"{:x}\",\"frame\":{}}}",
                            rec.handle, wv.display_frame
                        );
                        push_native_depth(
                            ctx,
                            "wipeoutvars",
                            rec.key,
                            json,
                            1,
                            &mut media_records,
                        )?;
                    }
                    LooksObject::GeoMapImage {
                        width,
                        height,
                        map_type,
                        image_bytes,
                        ..
                    } => {
                        let json = format!(
                            "{{\"kind\":\"geomapimage\",\"handle\":\"{:x}\",\"map_type\":{},\"width\":{:.6},\"height\":{:.6},\"image_bytes\":{}}}",
                            rec.handle, map_type, width, height, image_bytes
                        );
                        push_native_depth(ctx, "geomap", rec.key, json, 1, &mut media_records)?;
                    }
                    LooksObject::NavisworksModel { unit_scale: s, .. } => {
                        let json = format!(
                            "{{\"kind\":\"navisworksmodel\",\"handle\":\"{:x}\",\"unit_scale\":{:.6}}}",
                            rec.handle, s
                        );
                        push_native_depth(ctx, "navisworks", rec.key, json, 1, &mut media_records)?;
                    }
                    LooksObject::NavisworksModelDef {
                        source_file_name,
                        loaded,
                        ..
                    } => {
                        let mut json = format!(
                            "{{\"kind\":\"navisworksmodeldef\",\"handle\":\"{:x}\",\"loaded\":{}",
                            rec.handle,
                            if *loaded { "true" } else { "false" }
                        );
                        push_opt_str_field(&mut json, "source", source_file_name);
                        json.push('}');
                        push_native_depth(
                            ctx,
                            "navisworksdef",
                            rec.key,
                            json,
                            1,
                            &mut media_records,
                        )?;
                    }
                    LooksObject::Camera(cam) => {
                        let mut json =
                            format!("{{\"kind\":\"camera\",\"handle\":\"{:x}\"", rec.handle);
                        if let Some(vh) = cam.view_handle {
                            push_fmt(&mut json, format_args!(",\"view_handle\":\"{vh:x}\""));
                            if camera_views.contains(&vh) {
                                json.push_str(",\"linked\":true");
                            }
                        }
                        json.push('}');
                        push_native_depth(ctx, "camera", rec.key, json, 1, &mut style_records)?;
                    }
                    LooksObject::ImageDefReactor(_)
                    | LooksObject::PointCloudReactor { .. }
                    | LooksObject::PointCloudColorMap { .. } => {}
                }
            }
            _ => {}
        }
    }

    if external_pointclouds > 0 {
        losses.push(DwgLossCode::PointCloudExternal.note(format!(
            "{external_pointclouds} point cloud reference(s) point to external files not embedded in the drawing"
        )));
    }
    if !unresolved_color_books.is_empty() {
        losses.push(DwgLossCode::ColorBookUnresolved.note(format!(
            "{} entity color-book handle lookup(s) matched no DBCOLOR object",
            unresolved_color_books.len()
        )));
    }

    crate::looks::push_native_arena(token, ir, "looks_styles", style_records)?;
    crate::looks::push_native_arena(token, ir, "looks_lighting", light_records)?;
    crate::looks::push_native_arena(token, ir, "looks_render", render_records)?;
    crate::looks::push_native_arena(token, ir, "looks_ltypes", ltype_records)?;
    crate::looks::push_native_arena(token, ir, "looks_media", media_records)?;
    Ok(())
}

/// Resolves color, material, transparency, and entity visibility across every
/// body, occurrence, and PMI record emitted by all slices. Layer frozen/off
/// state stays on `PresentationLayer::visible`; only the entity's own
/// `invisible` bit marks the item hidden so objects are never dropped or
/// falsely hidden through layer `"0"`.
pub(crate) fn bind_all_appearances(
    db: &DwgDatabase,
    display_only: &BTreeSet<u64>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut unresolved_color_books: BTreeSet<u64> = BTreeSet::new();
    let def_index = crate::owners::DefinitionIndex::build(db, display_only);
    let layers = layer_lookup(db);
    let dbcolors: HashMap<u64, DwgColor> = collect_dbcolors(&db.objects).into_iter().collect();
    let mut material_ids: HashMap<u64, AppearanceId> = HashMap::new();
    let mut seen_colors: HashSet<[u8; 4]> = HashSet::new();
    let mut existing_bindings: HashSet<cadmpeg_ir::ids::AppearanceBindingId> = ir
        .model
        .appearance_bindings
        .iter()
        .map(|b| b.id.clone())
        .collect();
    let mut body_to_rec: HashMap<BodyId, &ObjectRecord> = HashMap::with_capacity(db.objects.len());
    let mut tess_to_rec: HashMap<cadmpeg_ir::ids::TessellationId, &ObjectRecord> = HashMap::new();
    let mut occ_to_rec: HashMap<cadmpeg_ir::ids::OccurrenceId, &ObjectRecord> = HashMap::new();
    let mut legacy_key_to_rec: HashMap<String, &ObjectRecord> = HashMap::new();
    let model_space_h = db.header.block_record_mspace.unwrap_or(0);

    for rec in &db.objects {
        if let ObjectPayload::Slice(payload) = &rec.payload {
            if let Some(LooksObject::Material(mat)) = payload.downcast_ref::<LooksObject>() {
                // Only materials carrying an explicit diffuse color or texture
                // override entity color; built-in Global/ByLayer/ByBlock and
                // ByObject materials defer to resolved ACI/true-color/alpha.
                if material_overrides_object_color(mat) {
                    material_ids.insert(rec.handle, ids::appearance_id(rec.key));
                }
            }
        }
        if !rec.is_entity {
            continue;
        }
        if let Some(oh) = rec.common.owner() {
            if display_only.contains(&oh) {
                continue;
            }
        }
        if matches!(rec.key, ObjectKey::Legacy { .. }) {
            legacy_key_to_rec.insert(rec.key.token(), rec);
        }
        body_to_rec.insert(ids::body_id(rec.key), rec);
        if let ObjectPayload::Slice(payload) = &rec.payload {
            let owner_h = rec.common.owner().unwrap_or(model_space_h);
            let owner_key = if owner_h != 0 {
                db.object_key(owner_h)
            } else {
                ObjectKey::Handle(0)
            };
            if payload.is::<crate::entities::mesh::Face3dEntity>()
                || payload.is::<crate::entities::mesh::SolidTraceEntity>()
                || payload.is::<crate::entities::mesh::PolylineMeshEntity>()
                || payload.is::<crate::entities::mesh::PolylinePfaceEntity>()
                || payload.is::<crate::entities::mesh::SubdMeshEntity>()
            {
                tess_to_rec.insert(ids::tessellation_id(rec.key), rec);
            } else if payload.is::<crate::structure::blocks::InsertData>() {
                occ_to_rec.insert(ids::occurrence_id(owner_key, rec.key), rec);
            } else if let Some(min) =
                payload.downcast_ref::<crate::structure::blocks::MinsertData>()
            {
                let cells = usize::from(min.num_rows.max(1))
                    .checked_mul(usize::from(min.num_cols.max(1)))
                    .map_or(crate::structure::MAX_MINSERT_CELLS, |total| {
                        total.min(crate::structure::MAX_MINSERT_CELLS)
                    });
                let mut emitted = 0_usize;
                for r in 0..min.num_rows.max(1) {
                    if emitted >= cells {
                        break;
                    }
                    for c in 0..min.num_cols.max(1) {
                        if emitted >= cells {
                            break;
                        }
                        occ_to_rec
                            .insert(ids::minsert_occurrence_id(owner_key, rec.key, r, c), rec);
                        let Some(next_emitted) = emitted.checked_add(1) else {
                            break;
                        };
                        emitted = next_emitted;
                    }
                }
            }
        }
    }

    let mut push_binding = |bid: cadmpeg_ir::ids::AppearanceBindingId,
                            target: AppearanceTarget,
                            look: &ResolvedLook,
                            visible: bool,
                            appearances: &mut Vec<Appearance>,
                            bindings: &mut Vec<AppearanceBinding>| {
        if !existing_bindings.insert(bid.clone()) {
            return;
        }
        let app_id = look
            .material_handle
            .and_then(|h| material_ids.get(&h).cloned())
            .unwrap_or_else(|| {
                ensure_color_appearance(look.color.to_rgba8(), &mut seen_colors, appearances)
            });
        let precedence = matches!(target, AppearanceTarget::Occurrence(_))
            .then_some(AppearancePrecedence::Nearest);
        bindings.push(AppearanceBinding {
            precedence,
            visible: Some(visible),
            ..AppearanceBinding::new(bid, target, app_id)
        });
    };

    let mut body_binding_counts: HashMap<ObjectKey, usize> = HashMap::new();
    for body in &mut ir.geometry.bodies {
        let rec = body_to_rec.get(&body.id).copied().or_else(|| {
            crate::structure::parse_handle_from_id(body.id.as_str())
                .and_then(|h| db.resolve_handle(h))
        });
        let Some(rec) = rec else {
            continue;
        };
        let CommonData::Entity(ent) = &rec.common else {
            continue;
        };
        let Some(look) = resolve_common_look(db, &rec.common, &layers, &dbcolors) else {
            continue;
        };
        if look.color_book_unresolved {
            unresolved_color_books.insert(rec.handle);
        }
        let visible = (ent.invisible & 1) == 0;
        let layer = ent.layer.and_then(|h| layers.get(&h).copied());
        let owner_h = ent.owner.unwrap_or(0);
        let has_override_mat = look
            .material_handle
            .is_some_and(|h| material_ids.contains_key(&h));
        body.visible = Some(visible);
        if !has_override_mat && inherits_from_enclosing(ent, layer, owner_h, &def_index) {
            body.color = None;
            continue;
        }
        body.color = Some(look.color);
        let ord = body_binding_counts.entry(rec.key).or_insert(0);
        let binding_id = if *ord == 0 {
            ids::appearance_binding_id("body", rec.key)
        } else {
            cadmpeg_ir::ids::AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("dwg", "look", "appearance-binding"),
                IdentityKey::encode_key_text(&format!("body-{}-{ord}", rec.key.token())),
            )
        };
        if let Some(next) = ord.checked_add(1) {
            *ord = next;
        }
        push_binding(
            binding_id,
            AppearanceTarget::Body(body.id.clone()),
            &look,
            visible,
            &mut ir.model.appearances,
            &mut ir.model.appearance_bindings,
        );
    }

    for tess in &mut ir.model.tessellations {
        let rec = tess_to_rec.get(&tess.id).copied().or_else(|| {
            crate::structure::parse_handle_from_id(tess.id.as_str())
                .and_then(|h| db.resolve_handle(h))
        });
        let Some(rec) = rec else {
            continue;
        };
        let CommonData::Entity(ent) = &rec.common else {
            continue;
        };
        let Some(look) = resolve_common_look(db, &rec.common, &layers, &dbcolors) else {
            continue;
        };
        if look.color_book_unresolved {
            unresolved_color_books.insert(rec.handle);
        }
        let visible = (ent.invisible & 1) == 0;
        let layer = ent.layer.and_then(|h| layers.get(&h).copied());
        let owner_h = ent.owner.unwrap_or(0);
        let has_override_mat = look
            .material_handle
            .is_some_and(|h| material_ids.contains_key(&h));
        let inherits =
            !has_override_mat && inherits_from_enclosing(ent, layer, owner_h, &def_index);
        if let Meshed::Definition {
            color,
            visible: tess_vis,
            ..
        } = &mut tess.of
        {
            *tess_vis = Some(visible);
            *color = (!inherits).then_some(look.color);
        }
        if inherits {
            continue;
        }
        let suffix = tess.id.as_str().rsplit_once('#').map_or("", |(_, s)| s);
        let binding_id = appearance_binding_id_for_kind("tess", suffix);
        push_binding(
            binding_id,
            AppearanceTarget::Tessellation(tess.id.clone()),
            &look,
            visible,
            &mut ir.model.appearances,
            &mut ir.model.appearance_bindings,
        );
    }

    for occ in &mut ir.model.occurrences {
        let Some(&rec) = occ_to_rec.get(&occ.id) else {
            continue;
        };
        let CommonData::Entity(ent) = &rec.common else {
            continue;
        };
        let Some(look) = resolve_common_look(db, &rec.common, &layers, &dbcolors) else {
            continue;
        };
        if look.color_book_unresolved {
            unresolved_color_books.insert(rec.handle);
        }
        let visible = (ent.invisible & 1) == 0;
        let layer = ent.layer.and_then(|h| layers.get(&h).copied());
        let owner_h = ent.owner.unwrap_or(0);
        let has_override_mat = look
            .material_handle
            .is_some_and(|h| material_ids.contains_key(&h));
        occ.visible = Some(visible);
        if !has_override_mat && inherits_from_enclosing(ent, layer, owner_h, &def_index) {
            continue;
        }
        let suffix = occ.id.as_str().rsplit_once('#').map_or("", |(_, s)| s);
        let binding_id = appearance_binding_id_for_kind("occ", suffix);
        push_binding(
            binding_id,
            AppearanceTarget::Occurrence(occ.id.clone()),
            &look,
            visible,
            &mut ir.model.appearances,
            &mut ir.model.appearance_bindings,
        );
    }

    if let Some(pmi_arena) = cadmpeg_core::text::NonBlankString::new("pmi") {
        for pmi in &ir.model.pmi {
            let rec = crate::structure::parse_handle_from_id(pmi.id.as_str())
                .and_then(|h| db.resolve_handle(h))
                .or_else(|| {
                    let (_, key) = pmi.id.as_str().split_once('#')?;
                    let (_, rest) = key.rsplit_once("-l")?;
                    let tok = format!("l{rest}");
                    legacy_key_to_rec.get(&tok).copied()
                });
            let Some(rec) = rec else {
                continue;
            };
            if !rec.is_entity {
                continue;
            }
            let CommonData::Entity(ent) = &rec.common else {
                continue;
            };
            let Some(look) = resolve_common_look(db, &rec.common, &layers, &dbcolors) else {
                continue;
            };
            if look.color_book_unresolved {
                unresolved_color_books.insert(rec.handle);
            }
            let visible = (ent.invisible & 1) == 0;
            let suffix = pmi.id.as_str().rsplit_once('#').map_or("", |(_, s)| s);
            let binding_id = appearance_binding_id_for_kind("pmi", suffix);
            push_binding(
                binding_id,
                AppearanceTarget::Record {
                    arena: pmi_arena.clone(),
                    id: cadmpeg_ir::ids::Identity::from(pmi.id.clone()),
                },
                &look,
                visible,
                &mut ir.model.appearances,
                &mut ir.model.appearance_bindings,
            );
        }
    }

    ir.model
        .appearances
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.appearances.dedup_by(|a, b| a.id == b.id);
    ir.model
        .appearance_bindings
        .sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
    ir.model.appearance_bindings.dedup_by(|a, b| a.id == b.id);
    if !unresolved_color_books.is_empty() {
        losses.push(DwgLossCode::ColorBookUnresolved.note(format!(
            "{} entity color-book handle lookup(s) matched no DBCOLOR object",
            unresolved_color_books.len()
        )));
    }
}

fn appearance_binding_id_for_kind(
    kind: &str,
    suffix: &str,
) -> cadmpeg_ir::ids::AppearanceBindingId {
    cadmpeg_ir::ids::AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("dwg", "look", "appearance-binding"),
        IdentityKey::encode_key_text(&format!("{kind}-{suffix}")),
    )
}

fn push_fmt(out: &mut String, args: std::fmt::Arguments<'_>) {
    if std::fmt::write(out, args).is_err() {}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::looks::types::MaterialObject;

    #[test]
    fn maps_material_texture_and_quad_wire() {
        let mat = MaterialObject {
            name: "Oak".to_owned(),
            diffuse: MaterialColor {
                flag: 1,
                factor: 1.0,
                rgb: 0x0080_4020,
            },
            opacity_percent: 0.75,
            ..MaterialObject::default()
        };
        let col = resolve_material_color(&mat.diffuse).expect("color");
        assert_eq!(col.to_rgba8(), [0x80, 0x40, 0x20, 0xFF]);

        let mut map = MaterialMap {
            filename: Some("oak.png".to_owned()),
            tiling: 1,
            ..MaterialMap::default()
        };
        map.transform[0] = 2.0;
        map.transform[5] = 3.0;
        map.transform[3] = 0.25;
        map.transform[7] = 0.5;
        let mut assets = Vec::new();
        let mut textures = Vec::new();
        push_material_texture(
            "diffuse",
            &map,
            ObjectKey::Handle(0x10),
            0,
            &mut assets,
            &mut textures,
        );
        assert_eq!(assets.len(), 1);
        assert_eq!(textures.len(), 1);

        let mut ir = CadIr::empty();
        let bid = push_closed_poly_wire(
            ClosedPolyWire {
                key: ObjectKey::Handle(0x12),
                ord: 0,
                corners: &[
                    [0.0, 0.0, 0.0],
                    [10.0, 0.0, 0.0],
                    [10.0, 5.0, 0.0],
                    [0.0, 5.0, 0.0],
                ],
                unit_scale: 1.0,
                label: "IMAGE",
                look: None,
                owner_def: &ids::root_definition_id(),
            },
            &mut ir,
        );
        assert!(bid.is_some());
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.curves.len(), 1);
    }

    #[test]
    fn global_material_preserves_color_and_insert_chain_inherits_byblock_and_layer_zero() {
        use crate::dialect::DwgVersion;
        use crate::looks::types::MaterialObject;
        use crate::model::{
            BlockHeaderEntry, DwgDatabase, LayerEntry, ObjectPayload, ObjectRecord,
        };
        use crate::record::{CommonData, CommonEntityData};
        use crate::structure::blocks::{seed_product_definitions, InsertData};
        use crate::structure::DocumentProperties;
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
        use cadmpeg_ir::appearance::AppearanceTarget;
        use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
        use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, Presentation};
        use cadmpeg_ir::references::InstanceTarget;
        use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
        use cadmpeg_ir::transform::Transform;

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        db.header.block_record_mspace = Some(0x10);
        db.header.insunits = Some(4);

        let make_ent = |handle: u64, owner: u64, layer: u64, color: DwgColor, material: u64| {
            CommonData::Entity(Box::new(CommonEntityData {
                handle,
                entmode: if owner == 0x10 { 2 } else { 0 },
                owner: Some(owner),
                layer: Some(layer),
                color,
                material_flags: if material != 0 { 3 } else { 0 },
                material: (material != 0).then_some(material),
                ..CommonEntityData::default()
            }))
        };

        // Built-in Global (diffuse.flag == 0), ByLayer (diffuse.flag == 1),
        // and ByBlock (diffuse.flag == 1) materials must NOT mask entity color.
        for (mh, mname, dflag) in [
            (0x0D, "Global", 0),
            (0x0E, "ByLayer", 1),
            (0x0F, "ByBlock", 1),
        ] {
            db.push_object(
                &ctx,
                ObjectRecord {
                    key: ObjectKey::Handle(mh),
                    handle: mh,
                    type_code: 500,
                    is_entity: false,
                    common: CommonData::Object(Box::default()),
                    payload: ObjectPayload::Slice(Box::new(LooksObject::Material(Box::new(
                        MaterialObject {
                            name: mname.to_owned(),
                            diffuse: MaterialColor {
                                flag: dflag,
                                factor: 1.0,
                                rgb: 0x00FF_FFFF,
                            },
                            opacity_percent: 1.0,
                            ..MaterialObject::default()
                        },
                    )))),
                    unconsumed_bits: 0,
                },
            )
            .unwrap();
        }

        // Layers: "0" (white) and "Walls" (cyan ACI 4).
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(0x20),
                handle: 0x20,
                type_code: 0x33,
                is_entity: false,
                common: CommonData::Object(Box::default()),
                payload: ObjectPayload::Layer(Box::new(LayerEntry {
                    name: "0".to_owned(),
                    color: DwgColor {
                        index: 7,
                        rgb: 0xC300_0007,
                        ..DwgColor::default()
                    },
                    material_handle: Some(0x0D),
                    ..LayerEntry::default()
                })),
                unconsumed_bits: 0,
            },
        )
        .unwrap();
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(0x21),
                handle: 0x21,
                type_code: 0x33,
                is_entity: false,
                common: CommonData::Object(Box::default()),
                payload: ObjectPayload::Layer(Box::new(LayerEntry {
                    name: "Walls".to_owned(),
                    color: DwgColor {
                        index: 4,
                        rgb: 0xC300_0004,
                        ..DwgColor::default()
                    },
                    material_handle: Some(0x0D),
                    ..LayerEntry::default()
                })),
                unconsumed_bits: 0,
            },
        )
        .unwrap();

        // Blocks: *Model_Space (0x10), inner block B (0x30), outer wrapper block A (0x40).
        for (h, name) in [(0x10, "*Model_Space"), (0x30, "B"), (0x40, "A")] {
            db.push_object(
                &ctx,
                ObjectRecord {
                    key: ObjectKey::Handle(h),
                    handle: h,
                    type_code: 0x31,
                    is_entity: false,
                    common: CommonData::Object(Box::default()),
                    payload: ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
                        key: Some(ObjectKey::Handle(h)),
                        name: name.to_owned(),
                        ..BlockHeaderEntry::default()
                    })),
                    unconsumed_bits: 0,
                },
            )
            .unwrap();
        }

        let by_layer = DwgColor {
            index: 256,
            rgb: 0xC000_0000,
            ..DwgColor::default()
        };
        let by_block = DwgColor {
            index: 0,
            rgb: 0xC100_0000,
            ..DwgColor::default()
        };
        let explicit_rgb = |r: u8, g: u8, b: u8, a: u8| DwgColor {
            index: 0,
            rgb: 0xC200_0000 | (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
            alpha_raw: Some(0x0200_0000 | u32::from(a)),
            ..DwgColor::default()
        };

        // Entities in block B: ByBlock (0x50, material ByBlock), layer-0 ByLayer (0x51),
        // explicit magenta (0x52, material ByLayer), ByBlock 3DFACE (0x53).
        for (h, layer, col, mat, is_face) in [
            (0x50, 0x21, by_block.clone(), 0x0F, false),
            (0x51, 0x20, by_layer.clone(), 0x0D, false),
            (
                0x52,
                0x20,
                explicit_rgb(0xFF, 0x00, 0xFF, 0x80),
                0x0E,
                false,
            ),
            (0x53, 0x21, by_block.clone(), 0x0D, true),
        ] {
            let payload = if is_face {
                ObjectPayload::Slice(Box::new(crate::entities::mesh::Face3dEntity {
                    corners: [
                        [0.0, 0.0, 0.0],
                        [1.0, 0.0, 0.0],
                        [1.0, 1.0, 0.0],
                        [1.0, 1.0, 0.0],
                    ],
                    invis_flags: 0,
                }))
            } else {
                ObjectPayload::Unparsed
            };
            db.push_object(
                &ctx,
                ObjectRecord {
                    key: ObjectKey::Handle(h),
                    handle: h,
                    type_code: if is_face { 0x1C } else { 0x13 },
                    is_entity: true,
                    common: make_ent(h, 0x30, layer, col, mat),
                    payload,
                    unconsumed_bits: 0,
                },
            )
            .unwrap();
        }

        // Inserts: I_red (0x60 in model, red), I_green (0x61 in model, green),
        // I_mid_inherit (0x62 in A, ByBlock), I_outer_blue (0x63 in model, blue).
        for (h, owner, proto, col) in [
            (0x60, 0x10, 0x30, explicit_rgb(0xFF, 0x00, 0x00, 0xFF)),
            (0x61, 0x10, 0x30, explicit_rgb(0x00, 0xFF, 0x00, 0xC0)),
            (0x62, 0x40, 0x30, by_block),
            (0x63, 0x10, 0x40, explicit_rgb(0x00, 0x00, 0xFF, 0xFF)),
        ] {
            db.push_object(
                &ctx,
                ObjectRecord {
                    key: ObjectKey::Handle(h),
                    handle: h,
                    type_code: 0x07,
                    is_entity: true,
                    common: make_ent(h, owner, 0x20, col, 0x0D),
                    payload: ObjectPayload::Slice(Box::new(InsertData {
                        block_header: proto,
                        ins_pt: [0.0; 3],
                        scale: [1.0; 3],
                        rotation: 0.0,
                        extrusion: [0.0, 0.0, 1.0],
                        has_attribs: false,
                        first_attrib: None,
                        last_attrib: None,
                        attribs: Vec::new(),
                        seqend: None,
                    })),
                    unconsumed_bits: 0,
                },
            )
            .unwrap();
        }

        // Model-space dimension (0x70) with both `dim-h70` and `dim-pres-h70`.
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(0x70),
                handle: 0x70,
                type_code: 0x15,
                is_entity: true,
                common: make_ent(0x70, 0x10, 0x21, explicit_rgb(0x11, 0x22, 0x33, 0xFF), 0x0D),
                payload: ObjectPayload::Unparsed,
                unconsumed_bits: 0,
            },
        )
        .unwrap();

        let mut ir = CadIr::empty();
        let display_only = BTreeSet::new();
        seed_product_definitions(&db, &DocumentProperties::default(), &display_only, &mut ir);

        let block_b_id = ids::block_definition_id(ObjectKey::Handle(0x30));
        let block_a_id = ids::block_definition_id(ObjectKey::Handle(0x40));
        let root_id = ids::root_definition_id();
        for h in [0x50, 0x51, 0x52] {
            let bid = ids::body_id(ObjectKey::Handle(h));
            ir.geometry
                .bodies
                .push(Body::new(bid.clone(), BodyKind::Wire));
            ir.model
                .product_definitions
                .iter_mut()
                .find(|d| d.id == block_b_id)
                .unwrap()
                .bodies
                .push(bid);
        }
        let mut tess = Tessellation::new(
            ids::tessellation_id(ObjectKey::Handle(0x53)),
            TessellationMesh::List {
                vertices: vec![
                    Point3::new(0.0, 0.0, 0.0),
                    Point3::new(1.0, 0.0, 0.0),
                    Point3::new(1.0, 1.0, 0.0),
                ],
                triangles: vec![[0, 1, 2]],
            },
            Vec::new(),
        )
        .unwrap();
        tess.of = Meshed::Definition {
            definition: block_b_id.clone(),
            name: None,
            color: None,
            visible: None,
        };
        ir.model.tessellations.push(tess);

        for (occ_h, owner_h, owner_id, proto_id) in [
            (0x60, 0x10, &root_id, &block_b_id),
            (0x61, 0x10, &root_id, &block_b_id),
            (0x62, 0x40, &block_a_id, &block_b_id),
            (0x63, 0x10, &root_id, &block_a_id),
        ] {
            let oid = ids::occurrence_id(ObjectKey::Handle(owner_h), ObjectKey::Handle(occ_h));
            ir.model
                .occurrences
                .push(cadmpeg_ir::products::Occurrence::new(
                    oid.clone(),
                    proto_id.clone(),
                    Some(Transform::identity()),
                ));
            ir.model
                .product_definitions
                .iter_mut()
                .find(|d| d.id == *owner_id)
                .unwrap()
                .occurrences
                .push(oid);
        }

        ir.model.pmi.push(PmiAnnotation::new(
            ids::pmi_id("dim", ObjectKey::Handle(0x70)),
            Vec::new(),
            PmiDefinition::Presentation(Presentation::new(None, None, Vec::new())),
        ));
        ir.model.pmi.push(PmiAnnotation::new(
            ids::pmi_id("dim-pres", ObjectKey::Handle(0x70)),
            Vec::new(),
            PmiDefinition::Presentation(Presentation::new(None, None, Vec::new())),
        ));

        let mut losses = Vec::new();
        bind_all_appearances(&db, &display_only, &mut ir, &mut losses);

        // Verify Global, ByLayer, and ByBlock materials did not mask colors.
        for mh in [0x0D, 0x0E, 0x0F] {
            assert!(
                ir.model
                    .appearance_bindings
                    .iter()
                    .all(|b| b.appearance != ids::appearance_id(ObjectKey::Handle(mh))),
                "built-in material 0x{mh:x} must not be bound"
            );
        }

        let occ_red = ids::occurrence_id(ObjectKey::Handle(0x10), ObjectKey::Handle(0x60));
        let occ_green = ids::occurrence_id(ObjectKey::Handle(0x10), ObjectKey::Handle(0x61));
        let occ_mid = ids::occurrence_id(ObjectKey::Handle(0x40), ObjectKey::Handle(0x62));
        let occ_blue = ids::occurrence_id(ObjectKey::Handle(0x10), ObjectKey::Handle(0x63));
        let path_red = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occ_red))]);
        let path_green = OccurrencePath(vec![PathStep::new(StepRef::Occurrence(occ_green))]);
        let path_nested = OccurrencePath(vec![
            PathStep::new(StepRef::Occurrence(occ_blue)),
            PathStep::new(StepRef::Occurrence(occ_mid)),
        ]);

        let eff = |entity: AppearanceTarget, path: OccurrencePath| {
            ir.effective_display_color(&InstanceTarget {
                entity,
                path: Some(path),
                state: None,
            })
            .unwrap()
            .map(Color::to_rgba8)
        };

        // ByBlock (0x50), layer-0 ByLayer (0x51), and ByBlock 3DFACE (0x53) inherit from every insert chain.
        for target in [
            AppearanceTarget::Body(ids::body_id(ObjectKey::Handle(0x50))),
            AppearanceTarget::Body(ids::body_id(ObjectKey::Handle(0x51))),
            AppearanceTarget::Tessellation(ids::tessellation_id(ObjectKey::Handle(0x53))),
        ] {
            assert_eq!(
                eff(target.clone(), path_red.clone()),
                Some([0xFF, 0x00, 0x00, 0xFF])
            );
            assert_eq!(
                eff(target.clone(), path_green.clone()),
                Some([0x00, 0xFF, 0x00, 0xC0])
            );
            assert_eq!(
                eff(target, path_nested.clone()),
                Some([0x00, 0x00, 0xFF, 0xFF])
            );
        }

        // Explicit color (0x52) always keeps its own RGBA (including alpha 0x80).
        let explicit_tgt = AppearanceTarget::Body(ids::body_id(ObjectKey::Handle(0x52)));
        assert_eq!(
            eff(explicit_tgt.clone(), path_red),
            Some([0xFF, 0x00, 0xFF, 0x80])
        );
        assert_eq!(
            eff(explicit_tgt.clone(), path_green),
            Some([0xFF, 0x00, 0xFF, 0x80])
        );
        assert_eq!(
            eff(explicit_tgt, path_nested),
            Some([0xFF, 0x00, 0xFF, 0x80])
        );

        // Both dim-h70 and dim-pres-h70 receive appearance bindings with color 0x112233FF.
        for pmi_kind in ["dim", "dim-pres"] {
            let pid = ids::pmi_id(pmi_kind, ObjectKey::Handle(0x70));
            let b = ir
                .model
                .appearance_bindings
                .iter()
                .find(|b| match &b.target.entity {
                    AppearanceTarget::Record { arena, id } => {
                        arena.as_str() == "pmi" && id.as_str() == pid.as_str()
                    }
                    _ => false,
                })
                .unwrap_or_else(|| panic!("missing appearance binding for {pmi_kind}"));
            let app = ir
                .model
                .appearances
                .iter()
                .find(|a| a.id == b.appearance)
                .unwrap();
            assert_eq!(
                app.base_color.map(Color::to_rgba8),
                Some([0x11, 0x22, 0x33, 0xFF])
            );
        }
        ctx.finish_session().unwrap();
    }

    #[test]
    fn unresolved_color_book_handle_reports_loss() {
        use crate::dialect::DwgVersion;
        use crate::looks::types::RasterImageObject;
        use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord};
        use crate::record::{CommonData, CommonEntityData};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        let rec = ObjectRecord {
            key: ObjectKey::Handle(0x42),
            handle: 0x42,
            type_code: 500,
            is_entity: true,
            common: CommonData::Entity(Box::new(CommonEntityData {
                handle: 0x42,
                color: DwgColor {
                    flag: 0x40,
                    ..DwgColor::default()
                },
                color_book_handle: Some(0x9999),
                ..CommonEntityData::default()
            })),
            payload: ObjectPayload::Slice(Box::new(LooksObject::RasterImage(Box::new(
                RasterImageObject {
                    is_wipeout: false,
                    class_version: 0,
                    origin: [0.0, 0.0, 0.0],
                    uvec: [1.0, 0.0, 0.0],
                    vvec: [0.0, 1.0, 0.0],
                    image_size: [10.0, 10.0],
                    imagedef_handle: None,
                    display_props: 0,
                    clipping: false,
                    brightness: 50,
                    contrast: 50,
                    fade: 0,
                    reactor_handle: None,
                    clip_mode: false,
                    clip_boundary_type: 0,
                    clip_verts: Vec::new(),
                },
            )))),
            unconsumed_bits: 0,
        };
        db.push_object(&ctx, rec).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::DwgCodec);
        apply(
            &ctx,
            token,
            &db,
            None,
            &BTreeSet::new(),
            &mut ir,
            &mut losses,
        )
        .unwrap();
        let code = crate::loss::DwgLossCode::ColorBookUnresolved.note("").code;
        assert!(
            losses.iter().any(|l| l.code == code),
            "expected color-book.unresolved loss, got: {losses:?}"
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn bind_all_appearances_unresolved_color_book_reports_loss() {
        use crate::dialect::DwgVersion;
        use crate::model::{DwgDatabase, ObjectPayload, ObjectRecord};
        use crate::record::{CommonData, CommonEntityData};
        use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
        let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        db.push_object(
            &ctx,
            ObjectRecord {
                key: ObjectKey::Handle(0x42),
                handle: 0x42,
                type_code: 19,
                is_entity: true,
                common: CommonData::Entity(Box::new(CommonEntityData {
                    handle: 0x42,
                    color: DwgColor {
                        flag: 0x40,
                        ..DwgColor::default()
                    },
                    color_book_handle: Some(0x9999),
                    ..CommonEntityData::default()
                })),
                payload: ObjectPayload::Unparsed,
                unconsumed_bits: 0,
            },
        )
        .unwrap();
        let mut ir = CadIr::empty();
        ir.geometry.bodies.push(Body::new(
            ids::body_id(ObjectKey::Handle(0x42)),
            BodyKind::Wire,
        ));
        let mut losses = Vec::new();
        bind_all_appearances(&db, &BTreeSet::new(), &mut ir, &mut losses);
        assert!(
            losses.iter().any(|l| {
                l.code.namespace() == "dwg" && l.code.local_code() == "color-book.unresolved"
            }),
            "expected color-book.unresolved from bind_all_appearances, got: {losses:?}"
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn material_states_ambient_and_specular_channels() {
        let mat = MaterialObject {
            name: "Painted".to_owned(),
            diffuse: MaterialColor {
                flag: 1,
                factor: 1.0,
                rgb: 0x00AA_BBCC,
            },
            ambient: MaterialColor {
                flag: 1,
                factor: 1.0,
                rgb: 0x0011_2233,
            },
            specular: MaterialColor {
                flag: 1,
                factor: 1.0,
                rgb: 0x0044_5566,
            },
            opacity_percent: 1.0,
            ..MaterialObject::default()
        };
        let mut mat_app = Appearance::new(ids::appearance_id(ObjectKey::Handle(0x90)));
        state_material_colors(&mut mat_app, &mat);
        for (key, byte) in [
            ("ambient.r", 0x11_u8),
            ("ambient.g", 0x22_u8),
            ("ambient.b", 0x33_u8),
            ("specular.r", 0x44_u8),
            ("specular.g", 0x55_u8),
            ("specular.b", 0x66_u8),
        ] {
            let expected = f64::from(byte) / 255.0;
            let got = mat_app.properties.get(key).expect(key).get();
            assert!((got - expected).abs() < 1e-9, "{key}: {got} vs {expected}");
        }
    }
}
