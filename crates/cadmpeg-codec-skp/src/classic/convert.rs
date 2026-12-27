// SPDX-License-Identifier: Apache-2.0
//! Converts decoded classic MFC slots into [`crate::model::SkpModel`].

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroU64;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;

use crate::model::{
    ArcParams, AttrValue, Axes, Camera, ClassificationSchema, Curve, CurveIdx, CurveKind, DefIdx,
    Definition, DefinitionKind, DiagnosticKind, DimConnection, DimStyle, Dimension, DimensionKind,
    DrawFlags, Edge, EdgeIdx, EdgeUse, EntityRef, Face, Font, FontIdx, GuideLine, GuidePoint,
    Instance, InstanceKind, Layer, LayerFolder, LayerFolderIdx, LayerIdx, LineStyle, LineStyleIdx,
    Loop, Material, MaterialIdx, ModelMetadata, OptionsProvider, RenderingOptions, Rgba, Scene,
    SectionPlane, SectionPlaneIdx, ShadowInfo, SkpFamily, SkpModel, SkpTransform, Span, Style,
    StyleIdx, Text, TextStyle, Texture, UvMapping, UvMappingIdx, Vertex, VertexIdx,
};

use super::objects::{
    ParsedClassic, RawAttrValue, RawCamera, RawConnBlock, RawDib, RawDrawBase, RawInstanceKind,
    RawObject, RawRenderingOptions, RawShadowInfo, RawSlot, RawTextureBlock,
};

/// Relative semi-axis mismatch above which an arc frame is treated as elliptical.
const ELLIPSE_RADIUS_REL_TOL: f64 = 1e-6;

/// Two-pass conversion preserving partial decoded sections and objects.
pub(super) fn to_model(
    ctx: &DecodeContext<'_>,
    mut parsed: ParsedClassic,
) -> Result<SkpModel, CodecError> {
    let mut meta = ModelMetadata::new(SkpFamily::Classic, parsed.version.clone());
    meta.guid = Some(parsed.guid);
    if !parsed.saved_path.is_empty() {
        meta.saved_path = Some(parsed.saved_path.clone());
    }
    if parsed.timestamp != 0 {
        meta.saved_timestamp = Some(parsed.timestamp);
    }
    if !parsed.description.is_empty() {
        meta.description = Some(parsed.description.clone());
    }
    meta.classic_header_flag = parsed.header_flag;
    if let Some(slot) = parsed.preview_slot {
        if let Some(RawObject::Dib(dib)) = obj_of(&parsed.slots, slot) {
            if dib.subtype == 4 {
                ctx.retain_bytes(u64_from_index(dib.bytes.len()), "classic preview PNG")?;
                meta.preview_thumbnail_png = Some(dib.bytes.clone());
            }
        }
    }

    let mut model = SkpModel::new(meta);
    let mut maps = Maps::default();

    // Options providers + model units name.
    for (name, entries) in &parsed.options {
        let mut map = BTreeMap::new();
        for (key, value) in entries {
            let converted = convert_attr_value(ctx, &mut model, value)?;
            if name == "UnitsOptions" && key == "LengthUnit" {
                if let AttrValue::Int32(code) = converted {
                    model.metadata.units_name = unit_name(code).map(str::to_owned);
                }
            }
            map.insert(key.clone(), converted);
        }
        model.options.push(OptionsProvider {
            name: name.clone(),
            entries: map,
        });
    }

    if let Some(slot) = parsed.model_attrs_slot {
        model.model_attr_dicts = convert_attr_container(ctx, &parsed.slots, &mut model, slot)?;
    }
    if let Some(cam) = &parsed.inline_camera {
        model.camera = Some(convert_camera(cam));
    } else if let Some(slot) = parsed.camera_slot {
        if let Some(RawObject::Camera(cam)) = obj_of(&parsed.slots, slot) {
            model.camera = Some(convert_camera(cam));
        }
    }
    if let Some(ro) = &parsed.rendering_options {
        model.rendering_options = Some(convert_ro(ro));
    }
    if let Some(sh) = &parsed.shadow_info {
        model.shadows = Some(convert_shadow(sh));
    }
    if let Some([origin, x, y, z]) = parsed.axes {
        model.axes = Some(Axes { origin, x, y, z });
    }

    // Pass 1: global tables (fonts, line styles, materials, layers, folders, styles, schemas).
    for &slot in &parsed.font_slots {
        register_font(&parsed.slots, &mut model, &mut maps, slot);
    }
    if let Some(ds) = &parsed.dim_style {
        let font = ds
            .font_slot
            .and_then(|s| register_font(&parsed.slots, &mut model, &mut maps, s));
        model.dim_style = Some(DimStyle {
            font,
            ..DimStyle::default()
        });
    }
    if let Some(ts) = &parsed.text_style {
        let font = ts
            .font_slot
            .and_then(|s| register_font(&parsed.slots, &mut model, &mut maps, s));
        model.text_style = Some(TextStyle {
            font,
            ..TextStyle::default()
        });
    }
    for &slot in &parsed.line_style_slots {
        register_line_style(&parsed.slots, &mut model, &mut maps, slot);
    }
    for &slot in &parsed.material_slots {
        register_material(ctx, &parsed.slots, &mut model, &mut maps, slot)?;
    }
    for &slot in &parsed.layer_slots {
        register_layer_inner(ctx, &parsed.slots, &mut model, &mut maps, slot, false)?;
    }
    model.active_layer = parsed
        .active_layer_slot
        .and_then(|s| maps.layers.get(&s).copied());
    if !parsed.root_layer_folder_slots.is_empty() {
        convert_layer_folders(
            ctx,
            &parsed.slots,
            &mut model,
            &maps,
            &parsed.root_layer_folder_slots,
        )?;
    }
    for &slot in &parsed.style_slots {
        register_style(&parsed.slots, &mut model, &mut maps, slot);
    }
    if let Some(slot) = parsed.active_style_slot {
        model.selected_style = maps.styles.get(&slot).copied();
    }
    if let Some(slot) = parsed.working_style_slot {
        if let Some(RawObject::Style { properties, .. }) = obj_of(&parsed.slots, slot) {
            if !properties.is_empty() {
                let xml = format_style_xml(properties);
                ctx.retain_bytes(u64_from_index(xml.len()), "classic working style XML")?;
                model.working_style_xml = Some(xml);
            }
        }
    }
    for &slot in &parsed.schema_slots {
        if let Some(RawObject::SchemaZipFile {
            dir_path,
            schema_name,
        }) = obj_of(&parsed.slots, slot)
        {
            ctx.retain_bytes(
                u64_from_index(size_of::<ClassificationSchema>()),
                "classic classification schema",
            )?;
            model.classification_schemas.push(ClassificationSchema {
                name: schema_name.clone(),
                dir_path: (!dir_path.is_empty()).then_some(dir_path.clone()),
                member_path: (!dir_path.is_empty()).then_some(dir_path.clone()),
            });
        }
    }

    // Reserve all CComponentDefinition indices before converting entity lists so
    // instances can resolve any definition slot regardless of order.
    for &slot in &parsed.definition_slots {
        let Some(RawObject::ComponentDefinition {
            pid,
            guid,
            name,
            description,
            path,
            timestamp,
            behaviour,
            kind,
            attrs,
            ..
        }) = obj_of(&parsed.slots, slot)
        else {
            continue;
        };
        let def_kind = match *kind {
            1 => DefinitionKind::Group,
            2 => DefinitionKind::Image,
            _ => DefinitionKind::Component,
        };
        let mut def = Definition::new(u64::from(slot), def_kind, name.clone());
        def.persistent_id = NonZeroU64::new(*pid);
        def.description.clone_from(description);
        def.guid = Some(*guid);
        def.path = (!path.is_empty()).then_some(path.clone());
        def.load_time = (*timestamp != 0).then_some(*timestamp);
        def.behaviour = behaviour.value;
        if let Some(attr_slot) = attrs {
            def.attr_dicts = convert_attr_container(ctx, &parsed.slots, &mut model, *attr_slot)?;
        }
        if let Some(idx) = DefIdx::from_usize(model.definitions.len()) {
            maps.defs.insert(slot, idx);
            model.index_entity(u64::from(slot), EntityRef::Definition(idx));
            model.definitions.push(def);
        }
    }

    // Index any layer/line style created inline on a definition.
    for &slot in &parsed.definition_slots {
        if let Some(RawObject::ComponentDefinition {
            layers,
            active_layer,
            ..
        }) = obj_of(&parsed.slots, slot)
        {
            for &ls in layers {
                register_layer(ctx, &parsed.slots, &mut model, &mut maps, ls)?;
            }
            if let Some(al) = active_layer {
                register_layer(ctx, &parsed.slots, &mut model, &mut maps, *al)?;
            }
        }
    }

    // Pass 2: convert root entities and each component definition's entities.
    convert_definition_entities(
        ctx,
        &parsed.slots,
        &mut model,
        &mut maps,
        DefIdx::ROOT,
        &parsed.root_entity_slots,
        parsed.root_active_section_slot,
    )?;
    for &def_slot in &parsed.definition_slots {
        let Some(&def_idx) = maps.defs.get(&def_slot) else {
            continue;
        };
        if let Some(RawObject::ComponentDefinition {
            entities,
            active_section,
            ..
        }) = obj_of(&parsed.slots, def_slot)
        {
            convert_definition_entities(
                ctx,
                &parsed.slots,
                &mut model,
                &mut maps,
                def_idx,
                entities,
                *active_section,
            )?;
        }
    }

    // Convert scenes (pages) after layers/styles/entities are indexed.
    for &slot in &parsed.page_slots {
        let Some(RawObject::ViewPage {
            pid,
            name,
            description,
            flags,
            camera,
            inline_camera,
            rendering_options,
            style,
            shadow_info,
            hidden_entities,
            hidden_layers,
            active_sections,
            include_in_animation,
            transition_time,
            delay_time,
            attrs,
        }) = obj_of(&parsed.slots, slot)
        else {
            continue;
        };
        let scene_camera = inline_camera.as_deref().map(convert_camera).or_else(|| {
            camera.and_then(|s| match obj_of(&parsed.slots, s) {
                Some(RawObject::Camera(cam)) => Some(convert_camera(cam)),
                _ => None,
            })
        });
        let scene_style =
            style.and_then(|s| register_style(&parsed.slots, &mut model, &mut maps, s));
        let attr_dicts = match attrs {
            Some(s) => convert_attr_container(ctx, &parsed.slots, &mut model, *s)?,
            None => Span::EMPTY,
        };
        let scene = Scene {
            entity_id: u64::from(slot),
            persistent_id: NonZeroU64::new(*pid),
            name: name.clone(),
            description: description.clone(),
            flags: *flags,
            camera: scene_camera,
            shadows: shadow_info.as_ref().map(convert_shadow),
            rendering_options: rendering_options.as_ref().map(convert_ro),
            axes: None,
            style: scene_style,
            hidden_layer_ids: hidden_layers.iter().map(|s| u64::from(*s)).collect(),
            hidden_entity_ids: hidden_entities.iter().map(|s| u64::from(*s)).collect(),
            active_section_id: active_sections.first().copied().map(u64::from),
            include_in_animation: *include_in_animation,
            transition_time: *transition_time,
            delay_time: *delay_time,
            attr_dicts,
        };
        if let Some(idx) = crate::model::SceneIdx::from_usize(model.scenes.len()) {
            model.index_entity(u64::from(slot), EntityRef::Scene(idx));
            model.scenes.push(scene);
        }
    }

    if let Some(reason) = parsed.stop_reason.take() {
        model.push_diagnostic(DiagnosticKind::MalformedRecord, reason, None);
    }

    Ok(model)
}

#[derive(Default)]
struct Maps {
    fonts: HashMap<u32, FontIdx>,
    line_styles: HashMap<u32, LineStyleIdx>,
    materials: HashMap<u32, MaterialIdx>,
    layers: HashMap<u32, LayerIdx>,
    layer_names: HashMap<String, LayerIdx>,
    styles: HashMap<u32, StyleIdx>,
    defs: HashMap<u32, DefIdx>,
}

#[derive(Default)]
struct DefBuildState {
    vertices: HashMap<u32, VertexIdx>,
    edges: HashMap<u32, EdgeIdx>,
    curves: HashMap<u32, CurveIdx>,
    curve_edge_lists: HashMap<CurveIdx, Vec<EdgeIdx>>,
    sections: HashMap<u32, SectionPlaneIdx>,
}

fn obj_of(slots: &[RawSlot], id: u32) -> Option<&RawObject> {
    let idx = index_from_u32(id.checked_sub(1)?);
    match slots.get(idx) {
        Some(RawSlot::Obj { data, .. }) => Some(data.as_ref()),
        _ => None,
    }
}

fn convert_layer_folders(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &Maps,
    root_folder_slots: &[u32],
) -> Result<(), CodecError> {
    let mut stack: Vec<(u32, Option<LayerFolderIdx>)> =
        root_folder_slots.iter().rev().map(|&s| (s, None)).collect();
    while let Some((slot, parent_idx)) = stack.pop() {
        let Some(RawObject::LayerGroup {
            pid,
            name,
            subfolders,
            layers,
            visible,
        }) = obj_of(slots, slot)
        else {
            continue;
        };
        let Some(fidx) = LayerFolderIdx::from_usize(model.layer_folders.len()) else {
            continue;
        };
        ctx.retain_bytes(
            u64_from_index(size_of::<LayerFolder>()),
            "classic layer folder",
        )?;
        let mut resolved_layers = Vec::new();
        for &layer_slot in layers {
            if let Some(&lidx) = maps.layers.get(&layer_slot) {
                resolved_layers.push(lidx);
                if let Some(layer) = model.layers.get_mut(lidx.index()) {
                    layer.folder = Some(fidx);
                }
            }
        }
        model.layer_folders.push(LayerFolder {
            entity_id: u64::from(slot),
            persistent_id: NonZeroU64::new(*pid),
            name: name.clone(),
            visible: *visible,
            parent: parent_idx,
            subfolders: Vec::new(),
            layers: resolved_layers,
        });
        if let Some(pidx) = parent_idx {
            if let Some(parent) = model.layer_folders.get_mut(pidx.index()) {
                parent.subfolders.push(fidx);
            }
        }
        model.index_entity(u64::from(slot), EntityRef::LayerFolder(fidx));
        for &child in subfolders.iter().rev() {
            stack.push((child, Some(fidx)));
        }
    }
    Ok(())
}

fn register_font(
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
) -> Option<FontIdx> {
    if let Some(&idx) = maps.fonts.get(&slot) {
        return Some(idx);
    }
    let Some(RawObject::SkFont {
        face,
        bold,
        italic,
        point_size,
        use_world_size,
        world_size,
    }) = obj_of(slots, slot)
    else {
        return None;
    };
    let idx = FontIdx::from_usize(model.fonts.len())?;
    model.fonts.push(Font {
        entity_id: u64::from(slot),
        face_name: face.clone(),
        italic: *italic,
        bold: *bold,
        point_size: *point_size,
        use_world_size: *use_world_size,
        world_size: *world_size,
    });
    maps.fonts.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::Font(idx));
    Some(idx)
}

fn register_line_style(
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
) -> Option<LineStyleIdx> {
    if let Some(&idx) = maps.line_styles.get(&slot) {
        return Some(idx);
    }
    let Some(RawObject::CustomLineStyle {
        pid,
        name,
        pattern,
        vals,
        ..
    }) = obj_of(slots, slot)
    else {
        return None;
    };
    let idx = LineStyleIdx::from_usize(model.line_styles.len())?;
    model.line_styles.push(LineStyle {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        name: name.clone(),
        pattern: pattern.clone(),
        width_scale: Some(vals[0]),
        length_scale: Some(vals[1]),
        line_type: None,
        user_flag: true,
    });
    maps.line_styles.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::LineStyle(idx));
    Some(idx)
}

fn register_material(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
) -> Result<Option<MaterialIdx>, CodecError> {
    if let Some(&idx) = maps.materials.get(&slot) {
        return Ok(Some(idx));
    }
    let Some(RawObject::Material {
        attrs,
        pid,
        name,
        color,
        avg_color,
        mat_type,
        colorize,
        transparency,
        use_transparency,
        texture,
    }) = obj_of(slots, slot)
    else {
        return Ok(None);
    };
    let attr_dicts = match attrs {
        Some(s) => convert_attr_container(ctx, slots, model, *s)?,
        None => Span::EMPTY,
    };
    let tex = match texture.as_ref() {
        Some(tb) => Some(convert_texture(ctx, slots, tb)?),
        None => None,
    };
    let display_color = if *mat_type == 1 {
        avg_color.unwrap_or(*color)
    } else {
        *color
    };
    let opacity = crate::model::opacity_from_transparency(*use_transparency, Some(*transparency));
    let alpha_byte = cadmpeg_core::convert::unit_f64_to_u8(opacity);
    let Some(idx) = MaterialIdx::from_usize(model.materials.len()) else {
        return Ok(None);
    };
    ctx.retain_bytes(u64_from_index(size_of::<Material>()), "classic material")?;
    model.materials.push(Material {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        name: name.clone(),
        display_name: None,
        color: Some(Rgba {
            r: display_color[0],
            g: display_color[1],
            b: display_color[2],
            a: alpha_byte,
        }),
        avg_color: avg_color.map(|c| Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a: c[3],
        }),
        kind: Some(*mat_type),
        use_alpha: *use_transparency,
        alpha: Some(opacity),
        colorized: *mat_type == 2,
        colorize_type: Some(*colorize),
        texture: tex,
        member_dir: None,
        xml: None,
        pbr: None,
        attr_dicts,
    });
    maps.materials.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::Material(idx));
    Ok(Some(idx))
}

fn register_layer(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
) -> Result<Option<LayerIdx>, CodecError> {
    register_layer_inner(ctx, slots, model, maps, slot, true)
}

fn register_layer_inner(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
    dedup_by_name: bool,
) -> Result<Option<LayerIdx>, CodecError> {
    if let Some(&idx) = maps.layers.get(&slot) {
        return Ok(Some(idx));
    }
    let Some(RawObject::Layer {
        attrs,
        pid,
        name,
        hidden,
        color,
        line_style,
        ..
    }) = obj_of(slots, slot)
    else {
        return Ok(None);
    };
    if dedup_by_name {
        if let Some(&existing) = maps.layer_names.get(name) {
            maps.layers.insert(slot, existing);
            model.index_entity(u64::from(slot), EntityRef::Layer(existing));
            return Ok(Some(existing));
        }
    }
    let ls = line_style.and_then(|s| register_line_style(slots, model, maps, s));
    let attr_dicts = match attrs {
        Some(s) => convert_attr_container(ctx, slots, model, *s)?,
        None => Span::EMPTY,
    };
    let Some(idx) = LayerIdx::from_usize(model.layers.len()) else {
        return Ok(None);
    };
    model.layers.push(Layer {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        name: name.clone(),
        visible: !*hidden,
        color: color.map(|c| Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a: c[3],
        }),
        material: None,
        line_style: ls,
        folder: None,
        attr_dicts,
    });
    maps.layers.insert(slot, idx);
    maps.layer_names.entry(name.clone()).or_insert(idx);
    model.index_entity(u64::from(slot), EntityRef::Layer(idx));
    Ok(Some(idx))
}

fn register_style(
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    slot: u32,
) -> Option<StyleIdx> {
    if let Some(&idx) = maps.styles.get(&slot) {
        return Some(idx);
    }
    let Some(RawObject::Style {
        pid,
        guid,
        src_path,
        name,
        description,
        properties,
        ..
    }) = obj_of(slots, slot)
    else {
        return None;
    };
    let idx = StyleIdx::from_usize(model.styles.len())?;
    model.styles.push(Style {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        guid: Some(*guid),
        name: name.clone(),
        description: description.clone(),
        path: (!src_path.is_empty()).then_some(src_path.clone()),
        member_path: None,
        xml: None,
        properties: properties.clone(),
    });
    maps.styles.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::Style(idx));
    Some(idx)
}

fn convert_definition_entities(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    def_idx: DefIdx,
    entity_slots: &[u32],
    active_section_slot: Option<u32>,
) -> Result<(), CodecError> {
    let mut state = DefBuildState::default();

    for &slot in entity_slots {
        let Some(obj) = obj_of(slots, slot) else {
            continue;
        };
        match obj {
            RawObject::Vertex { .. } => {
                // discarded-value: ensures standalone vertex is indexed in def.vertices and entity_index
                let _ = ensure_vertex(slots, model, def_idx, &mut state.vertices, slot);
            }
            RawObject::Edge { .. } => {
                // discarded-value: ensures loose edge is indexed in def.edges and entity_index
                let _ = ensure_edge(ctx, slots, model, maps, def_idx, &mut state, slot)?;
            }
            RawObject::Face {
                attrs,
                pid,
                draw,
                plane,
                loops,
                back_material,
            } => {
                let mat = match draw.material_slot {
                    Some(s) => register_material(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let back_mat = match back_material {
                    Some(s) => register_material(ctx, slots, model, maps, *s)?,
                    None => None,
                };
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let (attr_dicts, ftc_slot) = match attrs {
                    Some(s) => convert_face_attr_container(ctx, slots, model, *s)?,
                    None => (Span::EMPTY, None),
                };
                let (front_uv, back_uv) = match ftc_slot {
                    Some(fs) => push_face_uvs(ctx, slots, model, def_idx, fs)?,
                    None => (None, None),
                };
                let mut loop_records = Vec::new();
                for (li, &loop_slot) in loops.iter().enumerate() {
                    let Some(RawObject::Loop { flags, uses, .. }) = obj_of(slots, loop_slot) else {
                        continue;
                    };
                    let mut use_records = Vec::new();
                    for &use_slot in uses {
                        let Some(RawObject::EdgeUse { edge, reversed, .. }) =
                            obj_of(slots, use_slot)
                        else {
                            continue;
                        };
                        let Some(edge_slot) = edge else {
                            continue;
                        };
                        if let Some(edge_idx) =
                            ensure_edge(ctx, slots, model, maps, def_idx, &mut state, *edge_slot)?
                        {
                            use_records.push(EdgeUse {
                                edge: edge_idx,
                                reversed: *reversed,
                            });
                        }
                    }
                    let is_outer = if li == 0 { true } else { flags[0] != 0 };
                    if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                        let start = def.edge_uses.len();
                        let len = use_records.len();
                        def.edge_uses.extend(use_records);
                        let span = Span::from_usize(start, len).unwrap_or(Span::EMPTY);
                        loop_records.push(Loop {
                            edge_uses: span,
                            is_outer,
                        });
                    }
                }
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    let lstart = def.loops.len();
                    let llen = loop_records.len();
                    def.loops.extend(loop_records);
                    let loop_span = Span::from_usize(lstart, llen).unwrap_or(Span::EMPTY);
                    if let Some(fidx) = crate::model::FaceIdx::from_usize(def.faces.len()) {
                        def.faces.push(Face {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            plane: *plane,
                            loops: loop_span,
                            front_material: mat,
                            back_material: back_mat,
                            front_uv,
                            back_uv,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::Face(def_idx, fidx));
                    }
                }
            }
            RawObject::Instance {
                attrs,
                pid,
                inst_kind,
                draw,
                definition,
                transform,
                name,
                guid,
            } => {
                let Some(def_slot) = definition else {
                    continue;
                };
                let Some(&target_def) = maps.defs.get(def_slot) else {
                    model.push_diagnostic(
                        DiagnosticKind::DanglingReference,
                        format!("instance references unknown definition slot {def_slot}"),
                        Some(u64::from(slot)),
                    );
                    continue;
                };
                let mat = match draw.material_slot {
                    Some(s) => register_material(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                let kind = match inst_kind {
                    RawInstanceKind::Component => InstanceKind::Component,
                    RawInstanceKind::Group => InstanceKind::Group,
                    RawInstanceKind::Image => InstanceKind::Image,
                };
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(iidx) = crate::model::InstanceIdx::from_usize(def.instances.len()) {
                        def.instances.push(Instance {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            kind,
                            definition: target_def,
                            raw_def_entity_id: Some(u64::from(*def_slot)),
                            transform: SkpTransform::from_skp_13(*transform),
                            name: name.clone(),
                            guid: *guid,
                            material: mat,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::Instance(def_idx, iidx));
                    }
                }
            }
            RawObject::Text {
                attrs,
                pid,
                draw,
                font,
                screen,
                conn,
                leader,
                view_normal,
                leader_type,
                arrow_type,
                display_leader,
                text,
            } => {
                let mat = match draw.material_slot {
                    Some(s) => register_material(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let font_idx = font.and_then(|s| register_font(slots, model, maps, s));
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                if let Some(target_slot) = conn.target_slot {
                    if matches!(obj_of(slots, target_slot), Some(RawObject::Vertex { .. })) {
                        // discarded-value: ensures standalone target vertex is indexed for text attachment lookup
                        let _ =
                            ensure_vertex(slots, model, def_idx, &mut state.vertices, target_slot);
                    }
                }
                let screen_position = (*leader_type == 0 && conn.kind == 0).then_some(*screen);
                let up = (*leader_type == 1).then_some(*view_normal);
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(tidx) = crate::model::TextIdx::from_usize(def.texts.len()) {
                        def.texts.push(Text {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            body: text.clone(),
                            anchor: conn.params,
                            vector: *leader,
                            up,
                            attached_entity_id: conn.target_slot.map(u64::from),
                            font: font_idx,
                            arrow_type: Some(*arrow_type),
                            leader_type: Some(*leader_type),
                            has_leader: *display_leader,
                            screen_position,
                            material: mat,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::Text(def_idx, tidx));
                    }
                }
            }
            RawObject::DimensionLinear {
                attrs,
                pid,
                draw,
                text,
                font,
                c1,
                c2,
                normal,
                plane_x,
                axis,
                offset,
            } => {
                let mat = match draw.material_slot {
                    Some(s) => register_material(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let font_idx = font.and_then(|s| register_font(slots, model, maps, s));
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                for conn in [c1, c2] {
                    if let Some(target_slot) = conn.target_slot {
                        if matches!(obj_of(slots, target_slot), Some(RawObject::Vertex { .. })) {
                            // discarded-value: ensures standalone target vertex is indexed for dimension endpoint lookup
                            let _ = ensure_vertex(
                                slots,
                                model,
                                def_idx,
                                &mut state.vertices,
                                target_slot,
                            );
                        }
                    }
                }
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(didx) = crate::model::DimIdx::from_usize(def.dimensions.len()) {
                        def.dimensions.push(Dimension {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            kind: DimensionKind::Linear,
                            start: to_dim_conn(c1),
                            end: Some(to_dim_conn(c2)),
                            normal: Some(*normal),
                            x_axis: Some(*plane_x),
                            offset: Some(*offset),
                            radial_angle: None,
                            text: (!text.is_empty()).then_some(text.clone()),
                            arrow_type: None,
                            align_mode: Some(*axis),
                            font: font_idx,
                            material: mat,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::Dimension(def_idx, didx));
                    }
                }
            }
            RawObject::DimensionRadial {
                attrs,
                pid,
                draw,
                text,
                font,
                curve_slot,
                leader,
                is_diameter,
            } => {
                let mat = match draw.material_slot {
                    Some(s) => register_material(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let font_idx = font.and_then(|s| register_font(slots, model, maps, s));
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                let kind = if *is_diameter {
                    DimensionKind::Diameter
                } else {
                    DimensionKind::Radial
                };
                let dim_entity_id = u64::from(slot);
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(didx) = crate::model::DimIdx::from_usize(def.dimensions.len()) {
                        def.dimensions.push(Dimension {
                            entity_id: dim_entity_id,
                            persistent_id: NonZeroU64::new(*pid),
                            kind,
                            start: DimConnection {
                                point: [0.0, 0.0, 0.0],
                                target_entity_id: curve_slot.map(u64::from),
                                vertex_entity_id: None,
                                instance_path: Vec::new(),
                            },
                            end: None,
                            normal: None,
                            x_axis: None,
                            offset: Some(leader[1]),
                            radial_angle: Some(leader[0]),
                            text: (!text.is_empty()).then_some(text.clone()),
                            arrow_type: None,
                            align_mode: None,
                            font: font_idx,
                            material: mat,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(dim_entity_id, EntityRef::Dimension(def_idx, didx));
                    }
                }
            }
            RawObject::ConstructionLine {
                attrs,
                pid,
                draw,
                point,
                direction,
                start_param,
                end_param,
                stipple,
            } => {
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(gidx) =
                        crate::model::GuideLineIdx::from_usize(def.guide_lines.len())
                    {
                        def.guide_lines.push(GuideLine {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            point: *point,
                            direction: *direction,
                            start_param: *start_param,
                            end_param: *end_param,
                            stipple: *stipple,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::GuideLine(def_idx, gidx));
                    }
                }
            }
            RawObject::ConstructionPoint {
                attrs,
                pid,
                draw,
                position,
                from_position,
                display_as_line,
            } => {
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                let has_from =
                    from_position[0] != 0.0 || from_position[1] != 0.0 || from_position[2] != 0.0;
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(gidx) =
                        crate::model::GuidePointIdx::from_usize(def.guide_points.len())
                    {
                        def.guide_points.push(GuidePoint {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            position: *position,
                            from_position: has_from.then_some(*from_position),
                            display_as_line: *display_as_line,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        model.index_entity(u64::from(slot), EntityRef::GuidePoint(def_idx, gidx));
                    }
                }
            }
            RawObject::SectionPlane {
                attrs,
                pid,
                draw,
                plane,
                name,
                symbol,
            } => {
                let layer = match draw.layer_slot {
                    Some(s) => register_layer(ctx, slots, model, maps, s)?,
                    None => None,
                };
                let attr_dicts = match attrs {
                    Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                    None => Span::EMPTY,
                };
                if let Some(def) = model.definitions.get_mut(def_idx.index()) {
                    if let Some(sidx) = SectionPlaneIdx::from_usize(def.section_planes.len()) {
                        def.section_planes.push(SectionPlane {
                            entity_id: u64::from(slot),
                            persistent_id: NonZeroU64::new(*pid),
                            plane: *plane,
                            name: (!name.is_empty()).then_some(name.clone()),
                            symbol: (!symbol.is_empty()).then_some(symbol.clone()),
                            active: false,
                            layer,
                            flags: to_draw_flags(draw),
                            attr_dicts,
                        });
                        state.sections.insert(slot, sidx);
                        model.index_entity(u64::from(slot), EntityRef::SectionPlane(def_idx, sidx));
                    }
                }
            }
            _ => {}
        }
    }

    if let Some(def) = model.definitions.get_mut(def_idx.index()) {
        if let Some(sec_slot) = active_section_slot {
            if let Some(&sidx) = state.sections.get(&sec_slot) {
                def.active_section_plane = Some(sidx);
                if let Some(sp) = def.section_planes.get_mut(sidx.index()) {
                    sp.active = true;
                }
            }
        }

        for (cidx, edges) in state.curve_edge_lists {
            let (ordered, closed) = order_and_check_curve_chain(ctx, &def.edges, edges)?;
            let start = def.curve_edges.len();
            let len = ordered.len();
            let first = ordered.first().copied();
            let last = ordered.last().copied();
            def.curve_edges.extend(ordered);
            let span = Span::from_usize(start, len).unwrap_or(Span::EMPTY);
            if let Some(curve) = def.curves.get_mut(cidx.index()) {
                curve.edges = span;
                curve.first_edge = first;
                curve.last_edge = last;
                if let Ok(edge_count) = u32::try_from(len) {
                    curve.edge_count = edge_count;
                }
                curve.closed = closed;
            }
        }
    }
    Ok(())
}

/// Orders a curve's member edges by walking vertex adjacency and determines
/// whether the chain forms one closed simple cycle.
fn order_and_check_curve_chain(
    ctx: &DecodeContext<'_>,
    edges_arena: &[Edge],
    mut edges: Vec<EdgeIdx>,
) -> Result<(Vec<EdgeIdx>, bool), CodecError> {
    edges.sort_by_key(|e| e.0);
    let len = edges.len();
    if len == 0 {
        return Ok((edges, false));
    }
    if len == 1 {
        let e = &edges_arena[edges[0].index()];
        return Ok((edges, e.start == e.end));
    }

    let mut adj: HashMap<VertexIdx, Vec<usize>> = HashMap::new();
    for (local_idx, &eidx) in edges.iter().enumerate() {
        let e = &edges_arena[eidx.index()];
        adj.entry(e.start).or_default().push(local_idx);
        if e.end != e.start {
            adj.entry(e.end).or_default().push(local_idx);
        }
    }

    let all_deg_two = adj.values().all(|list| list.len() == 2);
    let start_vertex = if all_deg_two {
        edges_arena[edges[0].index()].start
    } else {
        match edges.iter().find_map(|&eidx| {
            let e = &edges_arena[eidx.index()];
            if adj.get(&e.start).is_some_and(|l| l.len() == 1) {
                Some(e.start)
            } else if adj.get(&e.end).is_some_and(|l| l.len() == 1) {
                Some(e.end)
            } else {
                None
            }
        }) {
            Some(v) => v,
            None => return Ok((edges, false)),
        }
    };

    let mut visited = ctx.alloc_filled(len, false, "classic curve chain visited")?;
    let mut ordered = Vec::new();
    ordered
        .try_reserve_exact(len)
        .map_err(|_| CodecError::InvalidInput("classic curve chain allocation failed".into()))?;
    let mut cur_vertex = start_vertex;
    while ordered.len() < len {
        let Some(neighbors) = adj.get(&cur_vertex) else {
            break;
        };
        let Some(&next_local) = neighbors.iter().find(|&&li| !visited[li]) else {
            break;
        };
        visited[next_local] = true;
        let eidx = edges[next_local];
        let e = &edges_arena[eidx.index()];
        ordered.push(eidx);
        cur_vertex = if e.start == cur_vertex {
            e.end
        } else {
            e.start
        };
    }

    if ordered.len() < len {
        for (li, &eidx) in edges.iter().enumerate() {
            if !visited[li] {
                ordered.push(eidx);
            }
        }
        return Ok((ordered, false));
    }

    let closed = all_deg_two && cur_vertex == start_vertex;
    Ok((ordered, closed))
}

fn ensure_vertex(
    slots: &[RawSlot],
    model: &mut SkpModel,
    def_idx: DefIdx,
    vertex_map: &mut HashMap<u32, VertexIdx>,
    slot: u32,
) -> Option<VertexIdx> {
    if let Some(&idx) = vertex_map.get(&slot) {
        return Some(idx);
    }
    let Some(RawObject::Vertex { pid, pos, .. }) = obj_of(slots, slot) else {
        return None;
    };
    let def = model.definitions.get_mut(def_idx.index())?;
    let idx = VertexIdx::from_usize(def.vertices.len())?;
    def.vertices.push(Vertex {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        pos: *pos,
    });
    vertex_map.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::Vertex(def_idx, idx));
    Some(idx)
}

fn ensure_curve(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    def_idx: DefIdx,
    curve_map: &mut HashMap<u32, CurveIdx>,
    slot: u32,
) -> Result<Option<CurveIdx>, CodecError> {
    if let Some(&idx) = curve_map.get(&slot) {
        return Ok(Some(idx));
    }
    let Some(obj) = obj_of(slots, slot) else {
        return Ok(None);
    };
    let curve = match obj {
        RawObject::Curve {
            attrs,
            pid,
            declared_segments,
        } => {
            let attr_dicts = match attrs {
                Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                None => Span::EMPTY,
            };
            Curve {
                entity_id: u64::from(slot),
                persistent_id: NonZeroU64::new(*pid),
                kind: CurveKind::Plain,
                edges: Span::EMPTY,
                first_edge: None,
                last_edge: None,
                edge_count: *declared_segments,
                closed: false,
                arc: None,
                attr_dicts,
            }
        }
        RawObject::ArcCurve {
            attrs,
            pid,
            declared_segments,
            center,
            normal,
            x_axis,
            y_axis,
            start_angle,
            end_angle,
        } => {
            let attr_dicts = match attrs {
                Some(s) => convert_attr_container(ctx, slots, model, *s)?,
                None => Span::EMPTY,
            };
            let rx =
                libm::sqrt(x_axis[0] * x_axis[0] + x_axis[1] * x_axis[1] + x_axis[2] * x_axis[2]);
            let ry =
                libm::sqrt(y_axis[0] * y_axis[0] + y_axis[1] * y_axis[1] + y_axis[2] * y_axis[2]);
            let x_unit = if rx.is_finite() && rx > 0.0 {
                [x_axis[0] / rx, x_axis[1] / rx, x_axis[2] / rx]
            } else {
                *x_axis
            };
            let y_unit = if ry.is_finite() && ry > 0.0 {
                [y_axis[0] / ry, y_axis[1] / ry, y_axis[2] / ry]
            } else {
                *y_axis
            };
            let minor_radius =
                ((rx - ry).abs() > ELLIPSE_RADIUS_REL_TOL * rx.max(ry).max(1.0)).then_some(ry);
            Curve {
                entity_id: u64::from(slot),
                persistent_id: NonZeroU64::new(*pid),
                kind: CurveKind::Arc,
                edges: Span::EMPTY,
                first_edge: None,
                last_edge: None,
                edge_count: *declared_segments,
                closed: false,
                arc: Some(ArcParams {
                    center: *center,
                    normal: *normal,
                    x_axis: x_unit,
                    y_axis: y_unit,
                    radius: rx,
                    minor_radius,
                    start_angle: *start_angle,
                    end_angle: *end_angle,
                    num_segments: *declared_segments,
                }),
                attr_dicts,
            }
        }
        _ => return Ok(None),
    };
    let Some(def) = model.definitions.get_mut(def_idx.index()) else {
        return Ok(None);
    };
    let Some(idx) = CurveIdx::from_usize(def.curves.len()) else {
        return Ok(None);
    };
    def.curves.push(curve);
    curve_map.insert(slot, idx);
    model.index_entity(u64::from(slot), EntityRef::Curve(def_idx, idx));
    Ok(Some(idx))
}

fn ensure_edge(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    maps: &mut Maps,
    def_idx: DefIdx,
    state: &mut DefBuildState,
    slot: u32,
) -> Result<Option<EdgeIdx>, CodecError> {
    if let Some(&idx) = state.edges.get(&slot) {
        return Ok(Some(idx));
    }
    let Some(RawObject::Edge {
        attrs,
        pid,
        draw,
        v1,
        v2,
        curve,
    }) = obj_of(slots, slot)
    else {
        return Ok(None);
    };
    let (Some(v1_slot), Some(v2_slot)) = (*v1, *v2) else {
        return Ok(None);
    };
    let Some(start) = ensure_vertex(slots, model, def_idx, &mut state.vertices, v1_slot) else {
        return Ok(None);
    };
    let Some(end) = ensure_vertex(slots, model, def_idx, &mut state.vertices, v2_slot) else {
        return Ok(None);
    };
    let curve_idx = match curve {
        Some(cs) => ensure_curve(ctx, slots, model, def_idx, &mut state.curves, *cs)?,
        None => None,
    };
    let mat = match draw.material_slot {
        Some(s) => register_material(ctx, slots, model, maps, s)?,
        None => None,
    };
    let layer = match draw.layer_slot {
        Some(s) => register_layer(ctx, slots, model, maps, s)?,
        None => None,
    };
    let attr_dicts = match attrs {
        Some(s) => convert_attr_container(ctx, slots, model, *s)?,
        None => Span::EMPTY,
    };
    let Some(def) = model.definitions.get_mut(def_idx.index()) else {
        return Ok(None);
    };
    let Some(idx) = EdgeIdx::from_usize(def.edges.len()) else {
        return Ok(None);
    };
    def.edges.push(Edge {
        entity_id: u64::from(slot),
        persistent_id: NonZeroU64::new(*pid),
        start,
        end,
        curve: curve_idx,
        material: mat,
        layer,
        flags: to_draw_flags(draw),
        attr_dicts,
    });
    state.edges.insert(slot, idx);
    if let Some(cidx) = curve_idx {
        state.curve_edge_lists.entry(cidx).or_default().push(idx);
    }
    model.index_entity(u64::from(slot), EntityRef::Edge(def_idx, idx));
    Ok(Some(idx))
}

fn convert_attr_container(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    slot: u32,
) -> Result<Span, CodecError> {
    let (span, _) = convert_face_attr_container(ctx, slots, model, slot)?;
    Ok(span)
}

fn convert_face_attr_container(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    slot: u32,
) -> Result<(Span, Option<u32>), CodecError> {
    let Some(RawObject::AttrContainer { children, .. }) = obj_of(slots, slot) else {
        return Ok((Span::EMPTY, None));
    };
    let mut dicts = Vec::new();
    let mut ftc_slot = None;
    for &child_slot in children {
        match obj_of(slots, child_slot) {
            Some(RawObject::AttrNamed { name, entries, .. }) => {
                let mut conv = Vec::new();
                for (key, value) in entries {
                    conv.push((key.clone(), convert_attr_value(ctx, model, value)?));
                }
                dicts.push((name.clone(), conv));
            }
            Some(RawObject::FaceTextureCoords { .. }) => {
                ftc_slot = Some(child_slot);
            }
            _ => {}
        }
    }
    Ok((model.push_attr_dicts(dicts), ftc_slot))
}

fn convert_attr_value(
    ctx: &DecodeContext<'_>,
    model: &mut SkpModel,
    raw: &RawAttrValue,
) -> Result<AttrValue, CodecError> {
    match raw {
        RawAttrValue::Nil => Ok(AttrValue::Nil),
        RawAttrValue::Bool(v) => Ok(AttrValue::Bool(*v)),
        RawAttrValue::Int32(v) => Ok(AttrValue::Int32(*v)),
        RawAttrValue::Float64(v) => Ok(AttrValue::Float64(*v)),
        RawAttrValue::Length(v) => Ok(AttrValue::Length(*v)),
        RawAttrValue::String(v) => Ok(AttrValue::String(v.clone())),
        RawAttrValue::Time(v) => Ok(AttrValue::Time(*v)),
        RawAttrValue::Point3d(v) => Ok(AttrValue::Point3d(*v)),
        RawAttrValue::Vector3d(v) => Ok(AttrValue::Vector3d(*v)),
        RawAttrValue::Array(root) => {
            enum Frame<'a> {
                Expand(&'a [RawAttrValue]),
                Leaf(&'a RawAttrValue),
                Finish(usize),
            }
            let mut top: Vec<AttrValue> = Vec::new();
            let mut work = vec![Frame::Expand(root.as_slice())];
            while let Some(frame) = work.pop() {
                match frame {
                    Frame::Expand(slice) => {
                        for item in slice.iter().rev() {
                            match item {
                                RawAttrValue::Array(sub) => {
                                    work.push(Frame::Finish(sub.len()));
                                    work.push(Frame::Expand(sub.as_slice()));
                                }
                                leaf => work.push(Frame::Leaf(leaf)),
                            }
                        }
                    }
                    Frame::Leaf(leaf) => {
                        ctx.retain_bytes(
                            u64_from_index(size_of::<AttrValue>()),
                            "classic attribute array item",
                        )?;
                        let val = match leaf {
                            RawAttrValue::Nil => AttrValue::Nil,
                            RawAttrValue::Bool(v) => AttrValue::Bool(*v),
                            RawAttrValue::Int32(v) => AttrValue::Int32(*v),
                            RawAttrValue::Float64(v) => AttrValue::Float64(*v),
                            RawAttrValue::Length(v) => AttrValue::Length(*v),
                            RawAttrValue::String(v) => AttrValue::String(v.clone()),
                            RawAttrValue::Time(v) => AttrValue::Time(*v),
                            RawAttrValue::Point3d(v) => AttrValue::Point3d(*v),
                            RawAttrValue::Vector3d(v) => AttrValue::Vector3d(*v),
                            RawAttrValue::Array(_) => {
                                model.push_diagnostic(
                                    DiagnosticKind::MalformedRecord,
                                    "unexpected nested attribute array in leaf frame",
                                    None,
                                );
                                AttrValue::Nil
                            }
                        };
                        top.push(val);
                    }
                    Frame::Finish(len) => {
                        let Some(split) = top.len().checked_sub(len) else {
                            model.push_diagnostic(
                                DiagnosticKind::MalformedRecord,
                                "attribute array stack underflow during conversion",
                                None,
                            );
                            continue;
                        };
                        let children = top.split_off(split);
                        let span = model.push_attr_array(children);
                        top.push(AttrValue::Array(span));
                    }
                }
            }
            Ok(AttrValue::Array(model.push_attr_array(top)))
        }
    }
}

fn push_face_uvs(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    model: &mut SkpModel,
    def_idx: DefIdx,
    ftc_slot: u32,
) -> Result<(Option<UvMappingIdx>, Option<UvMappingIdx>), CodecError> {
    let Some(RawObject::FaceTextureCoords {
        front_matrix,
        front_plane_vec,
        back_matrix,
        back_plane_vec,
        front_points,
        back_points,
        front_flags,
        back_flags,
        ..
    }) = obj_of(slots, ftc_slot)
    else {
        return Ok((None, None));
    };
    let Some(def) = model.definitions.get_mut(def_idx.index()) else {
        return Ok((None, None));
    };
    let push_side = |def: &mut crate::model::Definition,
                     flags: u32,
                     matrix: [f64; 9],
                     plane_vec: [f64; 3],
                     points: &[[f64; 4]]|
     -> Result<Option<UvMappingIdx>, CodecError> {
        let has_uv = (flags & 1) != 0;
        let has_plane = (flags & 2) != 0 || plane_vec.iter().any(|&v| v != 0.0);
        if !has_uv && !has_plane {
            return Ok(None);
        }
        let Some(idx) = UvMappingIdx::from_usize(def.uv_mappings.len()) else {
            return Ok(None);
        };
        let samples_bytes = points
            .len()
            .checked_mul(size_of::<([f64; 3], [f64; 3])>())
            .ok_or_else(|| CodecError::InvalidInput("UV sample byte size overflows".into()))?;
        let bytes = size_of::<UvMapping>()
            .checked_add(samples_bytes)
            .ok_or_else(|| CodecError::InvalidInput("UV mapping byte size overflows".into()))?;
        ctx.retain_bytes(u64_from_index(bytes), "classic face UV mapping")?;
        def.uv_mappings.push(UvMapping {
            samples: points
                .iter()
                .map(|p| ([p[2], p[3], 0.0], [p[0], p[1], 1.0]))
                .collect(),
            matrix: has_uv.then(|| mat3_to_mat4(matrix)),
            plane_vec: has_plane.then_some(plane_vec),
            source_tag: u16::try_from(flags).ok(),
        });
        Ok(Some(idx))
    };
    let front = push_side(
        def,
        *front_flags,
        *front_matrix,
        *front_plane_vec,
        front_points,
    )?;
    let back = push_side(def, *back_flags, *back_matrix, *back_plane_vec, back_points)?;
    Ok((front, back))
}

fn mat3_to_mat4(m: [f64; 9]) -> [f64; 16] {
    [
        m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6], m[7], m[8], 0.0, 0.0, 0.0, 0.0, 1.0,
    ]
}

fn format_style_xml(properties: &BTreeMap<String, String>) -> String {
    let mut xml = String::from("<style>");
    for (key, value) in properties {
        xml.push_str("<item id=\"");
        push_xml_escaped(&mut xml, key);
        xml.push_str("\"><variant>");
        push_xml_escaped(&mut xml, value);
        xml.push_str("</variant></item>");
    }
    xml.push_str("</style>");
    xml
}

fn push_xml_escaped(out: &mut String, s: &str) {
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
}

fn convert_texture(
    ctx: &DecodeContext<'_>,
    slots: &[RawSlot],
    tb: &RawTextureBlock,
) -> Result<Texture, CodecError> {
    let dib: Option<&RawDib> = tb.inline_dib.as_ref().or_else(|| {
        tb.dib_slot.and_then(|s| match obj_of(slots, s) {
            Some(RawObject::Dib(d)) => Some(d),
            _ => None,
        })
    });
    let (mime, image_bytes) = match dib {
        Some(d) => {
            ctx.retain_bytes(u64_from_index(d.bytes.len()), "classic texture image")?;
            (
                dib_mime(d.subtype).map(str::to_owned),
                Some(d.bytes.clone()),
            )
        }
        None => (None, None),
    };
    Ok(Texture {
        filename: (!tb.filename.is_empty()).then_some(tb.filename.clone()),
        member_path: None,
        width_inches: Some(tb.width_inches),
        height_inches: Some(tb.height_inches),
        color_mode: Some(tb.colorize),
        mime,
        image_bytes,
    })
}

fn dib_mime(subtype: u32) -> Option<&'static str> {
    match subtype {
        1 => Some("image/jpeg"),
        3 => Some("image/tiff"),
        4 => Some("image/png"),
        _ => None,
    }
}

fn convert_camera(c: &RawCamera) -> Camera {
    Camera {
        eye: c.eye,
        target: c.target,
        up: c.up,
        perspective: c.perspective,
        fov_deg: Some(c.fov_deg),
        height: Some(c.ortho_height),
        aspect_ratio: Some(c.aspect_ratio),
        fov_is_height: Some(c.fov_is_height),
        clip_near: Some(c.clip_near),
        clip_far: Some(c.clip_far),
        is_2d: c.is_2d,
        scale_2d: c.scale_2d,
        center_2d: c.center_2d,
        image_width: c.image_width,
        description: (!c.description.is_empty()).then_some(c.description.clone()),
    }
}

fn convert_ro(ro: &RawRenderingOptions) -> RenderingOptions {
    RenderingOptions {
        render_mode: ro.render_mode,
        display_color_by_layer: ro.display_color_by_layer,
        ..RenderingOptions::default()
    }
}

fn convert_shadow(sh: &RawShadowInfo) -> ShadowInfo {
    ShadowInfo {
        shadow_time: Some(sh.timestamp),
        daylight_savings: Some(sh.daylight_savings),
        city: (!sh.city.is_empty()).then_some(sh.city.clone()),
        country: (!sh.country.is_empty()).then_some(sh.country.clone()),
        longitude: Some(sh.longitude),
        latitude: Some(sh.latitude),
        tz_offset_hours: Some(sh.tz_offset),
        north_vector: Some(sh.north_vector),
        north_angle_deg: None,
        display_shadows: Some(sh.flags[0] != 0),
        display_north: Some(sh.flags[1] != 0),
        display_on_all_faces: Some(sh.flags[2] != 0),
        display_on_ground_plane: Some(sh.flags[3] != 0),
        edges_cast_shadows: None,
        light: Some(sh.light),
        dark: Some(sh.dark),
        use_sun_for_all_shading: Some(sh.use_sun),
    }
}

fn to_dim_conn(c: &RawConnBlock) -> DimConnection {
    DimConnection {
        point: c.params,
        target_entity_id: c.target_slot.map(u64::from),
        vertex_entity_id: c.extra_slot.map(u64::from),
        instance_path: c.path1.iter().map(|s| u64::from(*s)).collect(),
    }
}

fn to_draw_flags(d: &RawDrawBase) -> DrawFlags {
    d.flags
}

fn unit_name(code: i32) -> Option<&'static str> {
    match code {
        0 => Some("Inches"),
        1 => Some("Feet"),
        2 => Some("Millimeter"),
        3 => Some("Centimeter"),
        4 => Some("Meter"),
        _ => None,
    }
}
