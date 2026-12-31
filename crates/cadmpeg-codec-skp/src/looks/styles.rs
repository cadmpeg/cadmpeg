// SPDX-License-Identifier: Apache-2.0
//! Line styles, tag looks, viewport display styles, and rendering-options fallback.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::AppearanceId;
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;
use serde_json::{Map, Value};

use crate::ids;
use crate::model::{Layer, LineStyle, RenderingOptions, Rgba, SkpModel, Style};

use super::materials::{rgba_json, sanitize_basename};
use super::{bump, lookup_app, push_native, LooksTallies};

// Style item IDs present in both VFF `style.xml` and classic `CSkpStyle`.
const ITEM_EDGE_DISPLAY_MODE: &str = "1000";
const ITEM_EDGE_TYPE: &str = "1001";
const ITEM_EDGE_COLOR_MODE: &str = "1002";
const ITEM_EXTEND_LINES: &str = "1004";
const ITEM_LINE_EXTENSION: &str = "1005";
const ITEM_DRAW_SILHOUETTES: &str = "1006";
const ITEM_SILHOUETTE_WIDTH: &str = "1007";
const ITEM_DRAW_DEPTH_QUE: &str = "1008";
const ITEM_DEPTH_QUE_WIDTH: &str = "1009";
const ITEM_DRAW_LINE_ENDS: &str = "1010";
const ITEM_LINE_END_WIDTH: &str = "1011";
const ITEM_JITTER_EDGES: &str = "1012";
const ITEM_NPR_EDGE: &str = "1013";
const ITEM_FOREGROUND_COLOR: &str = "1014";
const ITEM_DRAW_BACK_EDGES: &str = "1015";
const ITEM_EDGE_HALO_FLAG: &str = "1016";

const ITEM_RENDER_MODE: &str = "2001";
const ITEM_FACE_FRONT_COLOR: &str = "2002";
const ITEM_FACE_BACK_COLOR: &str = "2003";
const ITEM_MODEL_TRANSPARENCY: &str = "2004";
const ITEM_MATERIAL_TRANSPARENCY: &str = "2005";
const ITEM_TRANSPARENCY_SORT: &str = "2006";
const ITEM_TEXTURE_ENABLED: &str = "2007";
const ITEM_TRANSPARENCY_FACTOR: &str = "2008";

const ITEM_BACKGROUND_COLOR: &str = "4000";
const ITEM_SKY_COLOR: &str = "4001";
const ITEM_DRAW_HORIZON: &str = "4002";
const ITEM_GROUND_COLOR: &str = "4003";
const ITEM_DRAW_GROUND: &str = "4004";
const ITEM_GROUND_TRANSPARENCY: &str = "4005";
const ITEM_DRAW_UNDERGROUND: &str = "4006";
const ITEM_HORIZON_COLOR: &str = "4007";

const ITEM_DISPLAY_WATERMARKS: &str = "5000";
const ITEM_WATERMARK_LIST: &str = "5001";

const ITEM_DISPLAY_COLOR_BY_LAYER: &str = "7011";

pub(super) struct TagLookInput<'a> {
    pub(super) layer: &'a Layer,
    pub(super) layer_key: u64,
    pub(super) color_bound_by_structure: bool,
    pub(super) material_app_ids: &'a [Option<AppearanceId>],
}

pub(super) struct StyleOutcome {
    pub(super) front_color: Option<Rgba>,
    pub(super) has_back_color: bool,
    pub(super) recorded: bool,
}

pub(super) fn record_line_style(
    ctx: &DecodeContext<'_>,
    line_style: &LineStyle,
    ls_key: u64,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let mut fields = Map::new();
    fields.insert("entity_id".to_owned(), Value::from(line_style.entity_id));
    fields.insert("name".to_owned(), Value::from(line_style.name.as_str()));
    fields.insert(
        "pattern".to_owned(),
        Value::from(line_style.pattern.as_str()),
    );
    if let Some(w) = line_style.width_scale.filter(|v| v.is_finite()) {
        fields.insert("width_scale".to_owned(), Value::from(w));
    }
    if let Some(l) = line_style.length_scale.filter(|v| v.is_finite()) {
        fields.insert("length_scale".to_owned(), Value::from(l));
    }
    if let Some(lt) = line_style.line_type {
        fields.insert("line_type".to_owned(), Value::from(lt));
    }
    fields.insert("user_flag".to_owned(), Value::from(line_style.user_flag));
    // discarded-value: push_native records tallies for dropped line style records
    let _ = push_native(
        ctx,
        out,
        ids::native_id("line-style", 0, ls_key),
        fields,
        tallies,
    )?;
    Ok(())
}

pub(super) fn record_tag_look(
    ctx: &DecodeContext<'_>,
    model: &SkpModel,
    input: &TagLookInput<'_>,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<(), CodecError> {
    let TagLookInput {
        layer,
        layer_key,
        color_bound_by_structure,
        material_app_ids,
    } = *input;
    let mat_color = layer
        .material
        .and_then(|idx| model.materials.get(idx.index()))
        .and_then(|mat| mat.color);
    let color = if color_bound_by_structure {
        None
    } else {
        layer.color.or(mat_color)
    };
    let app_id = layer
        .material
        .and_then(|idx| lookup_app(material_app_ids, idx));
    let line_style_id = layer
        .line_style
        .and_then(|idx| model.line_styles.get(idx.index()))
        .map(|ls| ls.entity_id);
    if color.is_none() && app_id.is_none() && line_style_id.is_none() {
        return Ok(());
    }
    let mut fields = Map::new();
    fields.insert("layer_entity_id".to_owned(), Value::from(layer.entity_id));
    fields.insert("name".to_owned(), Value::from(layer.name.as_str()));
    if let Some(c) = color {
        fields.insert("color".to_owned(), rgba_json(c));
    }
    if let Some(id) = app_id {
        fields.insert("appearance_id".to_owned(), Value::from(id.as_str()));
    }
    if let Some(ls_id) = line_style_id {
        fields.insert("line_style_entity_id".to_owned(), Value::from(ls_id));
    }
    if push_native(
        ctx,
        out,
        ids::native_id("tag-look", 0, layer_key),
        fields,
        tallies,
    )? {
        if color.is_some() {
            bump(&mut tallies.tag_colors)?;
        }
        if line_style_id.is_some() {
            bump(&mut tallies.tag_line_styles)?;
        }
    }
    Ok(())
}

/// Binds the active style's default front face colour onto the root product
/// definition and returns `true` when that binding is present in `ir`.
pub(super) fn bind_default_front_face_color(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    c: Rgba,
) -> Result<bool, CodecError> {
    let root_id = ids::root_definition_id();
    let Some(root_def) = ir
        .model
        .product_definitions
        .iter()
        .find(|pd| pd.id == root_id)
    else {
        return Ok(false);
    };
    let has_occurrences = !root_def.occurrences.is_empty();
    let Some(color) = Color::new(
        f64::from(c.r) / 255.0,
        f64::from(c.g) / 255.0,
        f64::from(c.b) / 255.0,
        1.0,
    ) else {
        return Ok(false);
    };
    let app_id = ids::color_appearance_id([c.r, c.g, c.b, 255]);
    if !ir.model.appearances.iter().any(|a| a.id == app_id) {
        let app_bytes = u64_from_index(app_id.as_str().len())
            .checked_add(48)
            .ok_or_else(|| CodecError::Malformed("skp default color size overflow".to_owned()))?;
        ctx.retain_bytes(app_bytes, "skp default front face color")?;
        ctx.charge_entities(1, "skp default front face color")?;
        ir.model.appearances.push(Appearance::of_color(
            app_id.clone(),
            "skp_default_face_color",
            color,
        ));
    }
    let bind_id = ids::appearance_binding_id("def", 0, 0, "default-front");
    if !ir.model.appearance_bindings.iter().any(|b| b.id == bind_id) {
        let bind_bytes = u64_from_index(bind_id.as_str().len())
            .checked_add(u64_from_index(app_id.as_str().len()))
            .and_then(|n| n.checked_add(64))
            .ok_or_else(|| CodecError::Malformed("skp default binding size overflow".to_owned()))?;
        ctx.retain_bytes(bind_bytes, "skp default front face color binding")?;
        ctx.charge_entities(1, "skp default front face color binding")?;
        let mut binding =
            AppearanceBinding::new(bind_id, AppearanceTarget::Definition(root_id), app_id);
        if has_occurrences {
            binding.precedence = Some(AppearancePrecedence::Nearest);
        }
        ir.model.appearance_bindings.push(binding);
    }
    Ok(true)
}

pub(super) fn record_style(
    ctx: &DecodeContext<'_>,
    style: &Style,
    is_selected: bool,
    working_xml: Option<&str>,
    working_props: Option<&BTreeMap<String, String>>,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<StyleOutcome, CodecError> {
    let mut watermarks: Vec<Value> = Vec::new();
    let mut npr_edge: Option<Map<String, Value>> = None;
    let props: Cow<'_, BTreeMap<String, String>> =
        if style.xml.is_some() || working_xml.is_some() || working_props.is_some() {
            let mut merged = style.properties.clone();
            if let Some(xml) = style.xml.as_deref() {
                parse_style_xml(xml, &mut merged, &mut watermarks, &mut npr_edge);
            }
            if let Some(overrides) = working_props {
                for (k, v) in overrides {
                    merged.insert(k.clone(), v.clone());
                }
            }
            if let Some(xml) = working_xml {
                // Working copy holds active toggles such as Color by Tag.
                let mut working_watermarks: Vec<Value> = Vec::new();
                let mut working_npr_edge: Option<Map<String, Value>> = None;
                parse_style_xml(
                    xml,
                    &mut merged,
                    &mut working_watermarks,
                    &mut working_npr_edge,
                );
                if !working_watermarks.is_empty() {
                    watermarks = working_watermarks;
                }
                if working_npr_edge.is_some() {
                    npr_edge = working_npr_edge;
                }
            }
            Cow::Owned(merged)
        } else {
            Cow::Borrowed(&style.properties)
        };

    let mut fields = Map::new();
    fields.insert("entity_id".to_owned(), Value::from(style.entity_id));
    fields.insert("name".to_owned(), Value::from(style.name.as_str()));
    if !style.description.is_empty() {
        fields.insert(
            "description".to_owned(),
            Value::from(style.description.as_str()),
        );
    }
    if let Some(path) = style.path.as_deref().filter(|s| !s.is_empty()) {
        fields.insert("path".to_owned(), Value::from(path));
    }
    fields.insert("active".to_owned(), Value::from(is_selected));

    let mut face_colors = Map::new();
    let front_color = parse_packed_color(&props, ITEM_FACE_FRONT_COLOR);
    if let Some(c) = front_color {
        face_colors.insert("front".to_owned(), rgba_json(c));
    }
    let back_color = parse_packed_color(&props, ITEM_FACE_BACK_COLOR);
    if let Some(c) = back_color {
        face_colors.insert("back".to_owned(), rgba_json(c));
    }
    if !face_colors.is_empty() {
        fields.insert("face_colors".to_owned(), Value::Object(face_colors));
    }

    let mut edges = Map::new();
    insert_u32_prop(&props, ITEM_EDGE_DISPLAY_MODE, "display_mode", &mut edges);
    insert_u32_prop(&props, ITEM_EDGE_TYPE, "edge_type", &mut edges);
    insert_u32_prop(&props, ITEM_EDGE_COLOR_MODE, "color_mode", &mut edges);
    insert_bool_prop(&props, ITEM_EXTEND_LINES, "extend_lines", &mut edges);
    insert_u32_prop(&props, ITEM_LINE_EXTENSION, "line_extension", &mut edges);
    insert_bool_prop(
        &props,
        ITEM_DRAW_SILHOUETTES,
        "draw_silhouettes",
        &mut edges,
    );
    insert_u32_prop(
        &props,
        ITEM_SILHOUETTE_WIDTH,
        "silhouette_width",
        &mut edges,
    );
    insert_bool_prop(&props, ITEM_DRAW_DEPTH_QUE, "draw_depth_que", &mut edges);
    insert_u32_prop(&props, ITEM_DEPTH_QUE_WIDTH, "depth_que_width", &mut edges);
    insert_bool_prop(&props, ITEM_DRAW_LINE_ENDS, "draw_line_ends", &mut edges);
    insert_u32_prop(&props, ITEM_LINE_END_WIDTH, "line_end_width", &mut edges);
    insert_bool_prop(&props, ITEM_JITTER_EDGES, "jitter_edges", &mut edges);
    if let Some(c) = parse_packed_color(&props, ITEM_FOREGROUND_COLOR) {
        edges.insert("foreground_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_BACK_EDGES, "draw_back_edges", &mut edges);
    insert_bool_prop(&props, ITEM_EDGE_HALO_FLAG, "edge_halo", &mut edges);
    if let Some(npr) = npr_edge {
        edges.insert("npr_edge".to_owned(), Value::Object(npr));
    }
    let has_edges = !edges.is_empty();
    if has_edges {
        fields.insert("edges".to_owned(), Value::Object(edges));
    }

    let mut backdrop = Map::new();
    if let Some(c) = parse_packed_color(&props, ITEM_BACKGROUND_COLOR) {
        backdrop.insert("background_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = parse_packed_color(&props, ITEM_SKY_COLOR) {
        backdrop.insert("sky_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_HORIZON, "sky_enabled", &mut backdrop);
    if let Some(c) = parse_packed_color(&props, ITEM_GROUND_COLOR) {
        backdrop.insert("ground_color".to_owned(), rgba_json(c));
    }
    insert_bool_prop(&props, ITEM_DRAW_GROUND, "ground_enabled", &mut backdrop);
    insert_u32_prop(
        &props,
        ITEM_GROUND_TRANSPARENCY,
        "ground_transparency",
        &mut backdrop,
    );
    insert_bool_prop(
        &props,
        ITEM_DRAW_UNDERGROUND,
        "draw_underground",
        &mut backdrop,
    );
    if let Some(c) = parse_packed_color(&props, ITEM_HORIZON_COLOR) {
        backdrop.insert("horizon_color".to_owned(), rgba_json(c));
    }
    let has_backdrop = !backdrop.is_empty();
    if has_backdrop {
        fields.insert("backdrop".to_owned(), Value::Object(backdrop));
    }

    let display_wm = props
        .get(ITEM_DISPLAY_WATERMARKS)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    let has_watermarks = display_wm || !watermarks.is_empty();
    if has_watermarks {
        let mut wm_obj = Map::new();
        wm_obj.insert("display".to_owned(), Value::from(display_wm));
        if !watermarks.is_empty() {
            wm_obj.insert("entries".to_owned(), Value::Array(watermarks));
        }
        fields.insert("watermarks".to_owned(), Value::Object(wm_obj));
    }

    let mut render = Map::new();
    insert_u32_prop(&props, ITEM_RENDER_MODE, "render_mode", &mut render);
    insert_bool_prop(
        &props,
        ITEM_MODEL_TRANSPARENCY,
        "model_transparency",
        &mut render,
    );
    insert_bool_prop(
        &props,
        ITEM_MATERIAL_TRANSPARENCY,
        "material_transparency",
        &mut render,
    );
    insert_u32_prop(
        &props,
        ITEM_TRANSPARENCY_SORT,
        "transparency_sort",
        &mut render,
    );
    insert_bool_prop(&props, ITEM_TEXTURE_ENABLED, "textures", &mut render);
    if let Some(v) = props
        .get(ITEM_TRANSPARENCY_FACTOR)
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite())
    {
        render.insert("transparency_factor".to_owned(), Value::from(v));
    }
    let color_by_tag = props
        .get(ITEM_DISPLAY_COLOR_BY_LAYER)
        .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
    if props.contains_key(ITEM_DISPLAY_COLOR_BY_LAYER) {
        render.insert("color_by_tag".to_owned(), Value::from(color_by_tag));
    }
    let has_render = !render.is_empty();
    if has_render {
        fields.insert("render".to_owned(), Value::Object(render));
    }

    let recorded = push_native(
        ctx,
        out,
        ids::native_id("style", 0, style.entity_id),
        fields,
        tallies,
    )?;
    if recorded {
        if has_edges {
            bump(&mut tallies.style_edge_settings)?;
        }
        if has_backdrop {
            bump(&mut tallies.style_backdrop)?;
        }
        if has_watermarks {
            bump(&mut tallies.style_watermarks)?;
        }
        if has_render {
            bump(&mut tallies.style_render_settings)?;
        }
    }
    if is_selected && color_by_tag {
        tallies.color_by_tag_active = true;
    }
    Ok(StyleOutcome {
        front_color,
        has_back_color: back_color.is_some(),
        recorded,
    })
}

pub(super) fn record_rendering_options_style(
    ctx: &DecodeContext<'_>,
    ro: &RenderingOptions,
    out: &mut Vec<NativeRecord>,
    tallies: &mut LooksTallies,
) -> Result<StyleOutcome, CodecError> {
    let mut fields = Map::new();
    fields.insert("source".to_owned(), Value::from("rendering_options"));
    fields.insert("active".to_owned(), Value::from(true));

    let mut face_colors = Map::new();
    if let Some(c) = ro.face_front_color {
        face_colors.insert("front".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.face_back_color {
        face_colors.insert("back".to_owned(), rgba_json(c));
    }
    if !face_colors.is_empty() {
        fields.insert("face_colors".to_owned(), Value::Object(face_colors));
    }

    let mut edges = Map::new();
    if let Some(v) = ro.edge_display_mode {
        edges.insert("display_mode".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.edge_color_mode {
        edges.insert("color_mode".to_owned(), Value::from(v));
    }
    let has_edges = !edges.is_empty();
    if has_edges {
        fields.insert("edges".to_owned(), Value::Object(edges));
    }

    let mut backdrop = Map::new();
    if let Some(c) = ro.background_color {
        backdrop.insert("background_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.sky_color {
        backdrop.insert("sky_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.horizon_color {
        backdrop.insert("horizon_color".to_owned(), rgba_json(c));
    }
    if let Some(c) = ro.ground_color {
        backdrop.insert("ground_color".to_owned(), rgba_json(c));
    }
    if let Some(v) = ro.display_fog {
        backdrop.insert("display_fog".to_owned(), Value::from(v));
    }
    if let Some(c) = ro.fog_color {
        backdrop.insert("fog_color".to_owned(), rgba_json(c));
    }
    let has_backdrop = !backdrop.is_empty();
    if has_backdrop {
        fields.insert("backdrop".to_owned(), Value::Object(backdrop));
    }

    let mut render = Map::new();
    if let Some(v) = ro.render_mode {
        render.insert("render_mode".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.display_color_by_layer {
        render.insert("color_by_tag".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.draw_hidden_geometry {
        render.insert("draw_hidden_geometry".to_owned(), Value::from(v));
    }
    if let Some(v) = ro.draw_hidden_objects {
        render.insert("draw_hidden_objects".to_owned(), Value::from(v));
    }
    let has_render = !render.is_empty();
    if has_render {
        fields.insert("render".to_owned(), Value::Object(render));
    }

    let mut recorded = false;
    if fields.len() > 2 {
        recorded = push_native(
            ctx,
            out,
            ids::native_id("style-render-opts", 0, 0),
            fields,
            tallies,
        )?;
        if recorded {
            if has_edges {
                bump(&mut tallies.style_edge_settings)?;
            }
            if has_backdrop {
                bump(&mut tallies.style_backdrop)?;
            }
            if has_render {
                bump(&mut tallies.style_render_settings)?;
            }
        }
    }
    Ok(StyleOutcome {
        front_color: ro.face_front_color,
        has_back_color: ro.face_back_color.is_some(),
        recorded,
    })
}

/// Walks `<item>` elements once without re-scanning nested subtrees.
fn parse_style_xml(
    xml: &str,
    props: &mut BTreeMap<String, String>,
    watermarks: &mut Vec<Value>,
    npr_edge: &mut Option<Map<String, Value>>,
) {
    let Ok(doc) = roxmltree::Document::parse(xml) else {
        return;
    };
    let mut stack: Vec<roxmltree::Node<'_, '_>> = vec![doc.root_element()];
    while let Some(node) = stack.pop() {
        if node.tag_name().name() == "item" {
            if let Some(id) = node.attribute("id") {
                parse_style_item(node, id, props, watermarks, npr_edge);
            }
            continue;
        }
        let mut children: Vec<roxmltree::Node<'_, '_>> = node
            .children()
            .filter(roxmltree::Node::is_element)
            .collect();
        children.reverse();
        stack.extend(children);
    }
}

fn parse_style_item(
    node: roxmltree::Node<'_, '_>,
    id: &str,
    props: &mut BTreeMap<String, String>,
    watermarks: &mut Vec<Value>,
    npr_edge: &mut Option<Map<String, Value>>,
) {
    if id == ITEM_NPR_EDGE {
        if let Some(npr) = node
            .descendants()
            .find(|n| n.is_element() && n.tag_name().name() == "nprEdge")
        {
            let mut entry = Map::new();
            for (attr, out_key) in [
                ("dropoutLength", "dropout_length"),
                ("fadeFactor", "fade_factor"),
                ("width", "width"),
                ("useHalo", "use_halo"),
                ("haloLength", "halo_length"),
                ("numProtos", "num_protos"),
            ] {
                if let Some(val) = npr.attribute(attr) {
                    entry.insert(out_key.to_owned(), Value::from(val));
                }
            }
            let lengths: Vec<Value> = npr
                .descendants()
                .filter(|n| n.is_element() && n.tag_name().name() == "length")
                .filter_map(|n| n.text().map(str::trim))
                .filter(|s| !s.is_empty())
                .map(Value::from)
                .collect();
            if !lengths.is_empty() {
                entry.insert("lengths".to_owned(), Value::Array(lengths));
            }
            if !entry.is_empty() {
                *npr_edge = Some(entry);
            }
        }
    } else if id == ITEM_WATERMARK_LIST {
        for si in node
            .descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "screenimage")
        {
            let Some(name) = si.attribute("name") else {
                continue;
            };
            if name == "<MODEL SPACE>" {
                continue;
            }
            let mut entry = Map::new();
            entry.insert("name".to_owned(), Value::from(name));
            for (attr, out_key) in [
                ("position", "position"),
                ("tiled", "tiled"),
                ("stretched", "stretched"),
                ("maintainAR", "maintain_ar"),
                ("background", "background"),
                ("alphaScale", "alpha_scale"),
                ("scale", "scale"),
                ("fittingType", "fitting_type"),
                ("stretchType", "stretch_type"),
                ("intensForAlpha", "intensity_for_alpha"),
            ] {
                if let Some(val) = si.attribute(attr) {
                    entry.insert(out_key.to_owned(), Value::from(val));
                }
            }
            if let Some(img) = si
                .descendants()
                .find(|n| n.is_element() && n.tag_name().name() == "image")
            {
                if let Some(path) = img.attribute("path").and_then(sanitize_basename) {
                    entry.insert("image".to_owned(), Value::from(path));
                }
            }
            watermarks.push(Value::Object(entry));
        }
    } else if let Some(variant) = node
        .children()
        .find(|n| n.is_element() && n.tag_name().name() == "variant")
    {
        if let Some(text) = variant.text().map(str::trim).filter(|s| !s.is_empty()) {
            props.insert(id.to_owned(), text.to_owned());
        }
    }
}

fn parse_packed_color(props: &BTreeMap<String, String>, key: &str) -> Option<Rgba> {
    let raw = props.get(key)?;
    let packed = if let Ok(signed) = raw.parse::<i32>() {
        u32::from_ne_bytes(signed.to_ne_bytes())
    } else if let Ok(unsigned) = raw.parse::<u32>() {
        unsigned
    } else {
        return None;
    };
    let [r, g, b, a] = packed.to_le_bytes();
    Some(Rgba { r, g, b, a })
}

fn insert_u32_prop(
    props: &BTreeMap<String, String>,
    key: &str,
    out_key: &str,
    out: &mut Map<String, Value>,
) {
    if let Some(v) = props.get(key).and_then(|s| s.parse::<i64>().ok()) {
        out.insert(out_key.to_owned(), Value::from(v));
    }
}

fn insert_bool_prop(
    props: &BTreeMap<String, String>,
    key: &str,
    out_key: &str,
    out: &mut Map<String, Value>,
) {
    if let Some(s) = props.get(key) {
        let val = s == "1" || s.eq_ignore_ascii_case("true");
        out.insert(out_key.to_owned(), Value::from(val));
    }
}
