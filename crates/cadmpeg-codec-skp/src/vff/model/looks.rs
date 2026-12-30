// SPDX-License-Identifier: Apache-2.0
//! VFF materials, UV placements, tags, tag folders, line styles, and display styles.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, Rollback, View};
use cadmpeg_core::CodecError;

use crate::model::{
    DiagnosticKind, EntityRef, Layer, LayerFolder, LayerFolderIdx, LayerIdx, LineStyle,
    LineStyleIdx, Material, MaterialIdx, RenderingOptions, SkpModel, Span, Style, StyleIdx,
    UvMapping,
};

use super::super::tags::{
    TAG_ENTITY_BASE, TAG_FACE_UV_BACK, TAG_FACE_UV_FLAGS, TAG_FACE_UV_FRONT, TAG_FACE_UV_MATRIX,
    TAG_FACE_UV_PIN, TAG_FACE_UV_PINS, TAG_FACE_UV_PIN_PT, TAG_FACE_UV_PIN_UV, TAG_FACE_UV_PROJ,
    TAG_FACE_UV_SIDE, TAG_LAYER, TAG_LAYER_ACTIVE, TAG_LAYER_FOLDER, TAG_LAYER_FOLDERS,
    TAG_LAYER_FOLDER_ITEMS, TAG_LAYER_FOLDER_NAME, TAG_LAYER_FOLDER_SUBS, TAG_LAYER_FOLDER_VIS,
    TAG_LAYER_HIDDEN, TAG_LAYER_LINESTYLE, TAG_LAYER_LIST, TAG_LAYER_MATERIAL, TAG_LAYER_NAME,
    TAG_LAYER_SECTION, TAG_LINESTYLE, TAG_LINESTYLE_LENGTH_SCALE, TAG_LINESTYLE_LIST,
    TAG_LINESTYLE_MGR, TAG_LINESTYLE_NAME, TAG_LINESTYLE_PATTERN, TAG_LINESTYLE_TYPE,
    TAG_LINESTYLE_USER_FLAG, TAG_LINESTYLE_WIDTH_SCALE, TAG_MATERIAL, TAG_MATERIAL_ACTIVE,
    TAG_MATERIAL_LIST, TAG_MATERIAL_NAME, TAG_MATERIAL_SECTION, TAG_RO_BACKGROUND_COLOR,
    TAG_RO_CONTAINER, TAG_RO_DISPLAY_COLOR_BY_LAYER, TAG_RO_DISPLAY_FOG,
    TAG_RO_DRAW_HIDDEN_GEOMETRY, TAG_RO_DRAW_HIDDEN_OBJECTS, TAG_RO_EDGE_COLOR_MODE,
    TAG_RO_EDGE_DISPLAY_MODE, TAG_RO_FACE_BACK_COLOR, TAG_RO_FACE_FRONT_COLOR, TAG_RO_FOG_COLOR,
    TAG_RO_GROUND_COLOR, TAG_RO_HORIZON_COLOR, TAG_RO_RENDER_MODE, TAG_RO_SKY_COLOR, TAG_STYLE,
    TAG_STYLE_DESC, TAG_STYLE_GUID, TAG_STYLE_LIST, TAG_STYLE_MGR, TAG_STYLE_NAME, TAG_STYLE_PATH,
    TAG_STYLE_SELECTED, TAG_STYLE_WORKING,
};
use super::super::tlv::{
    is_all_zero, read_f64_array, read_guid_16, read_len_prefixed_id_list_charged, read_u32_exact,
    read_utf8_charged, read_var_le_u64, unpack_abgr_u32,
};

use super::{add_depth, PendingLayerRefs, VffBuilder};

impl VffBuilder {
    pub(in crate::vff) fn parse_face_uv_record(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        out: &mut [Option<UvMapping>; 2],
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "face uv") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp face uv")?;
        while let Some((side_tag, mut side_val)) = self.next_tlv(&mut payload, "face uv") {
            let side_idx = match side_tag {
                TAG_FACE_UV_FRONT => 0,
                TAG_FACE_UV_BACK => 1,
                _ => continue,
            };
            while let Some((wrap_tag, mut wrap_val)) = self.next_tlv(&mut side_val, "face uv side")
            {
                if wrap_tag != TAG_FACE_UV_SIDE {
                    continue;
                }
                let local_arena = DecodeArena::new();
                let uv_res: Result<Option<UvMapping>, Rollback<CodecError>> =
                    ctx.try_transaction(&local_arena, |task| {
                        let mut flags = 0_u32;
                        let mut matrix = None;
                        let mut plane_vec = None;
                        let mut samples = Vec::new();
                        let sample_cost = u64_from_index(size_of::<([f64; 3], [f64; 3])>());
                        while let Some((ft, fval)) = self.next_tlv(&mut wrap_val, "face uv field") {
                            match ft {
                                TAG_FACE_UV_FLAGS => {
                                    if let Some(parsed) = read_u32_exact(fval.window()) {
                                        flags = parsed;
                                    }
                                }
                                TAG_FACE_UV_MATRIX => {
                                    if let Some(m) = read_f64_array::<9>(fval.window()) {
                                        matrix = Some([
                                            m[0], m[1], m[2], 0.0, m[3], m[4], m[5], 0.0, m[6],
                                            m[7], m[8], 0.0, 0.0, 0.0, 0.0, 1.0,
                                        ]);
                                    }
                                }
                                TAG_FACE_UV_PROJ => {
                                    plane_vec = read_f64_array::<3>(fval.window());
                                }
                                TAG_FACE_UV_PINS => {
                                    let mut pins = fval;
                                    while let Some((pt, mut pval)) =
                                        self.next_tlv(&mut pins, "face uv pin")
                                    {
                                        if pt != TAG_FACE_UV_PIN {
                                            continue;
                                        }
                                        let mut uv = None;
                                        let mut xy = None;
                                        while let Some((ct, cval)) =
                                            self.next_tlv(&mut pval, "face uv pin coord")
                                        {
                                            match ct {
                                                TAG_FACE_UV_PIN_UV => {
                                                    uv = read_f64_array::<2>(cval.window());
                                                }
                                                TAG_FACE_UV_PIN_PT => {
                                                    xy = read_f64_array::<2>(cval.window());
                                                }
                                                _ => {}
                                            }
                                        }
                                        if let (Some([sx, sy]), Some([px, py])) = (uv, xy) {
                                            task.retain_bytes(sample_cost, "skp face uv sample")?;
                                            samples.push(([px, py, 0.0], [sx, sy, 1.0]));
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                        if (flags & 1) != 0 || plane_vec.is_some() || !samples.is_empty() {
                            task.retain_bytes(
                                u64_from_index(size_of::<UvMapping>()),
                                "skp face uv mapping",
                            )?;
                            task.charge_entities(1, "skp face uv mapping")?;
                            Ok(Some(UvMapping {
                                samples,
                                matrix,
                                plane_vec,
                                source_tag: Some(side_tag),
                            }))
                        } else {
                            Ok(None)
                        }
                    });
                match uv_res {
                    Ok(Some(uv)) => out[side_idx] = Some(uv),
                    Ok(None) => {}
                    Err(Rollback::Unfit | Rollback::Failed(_)) => {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "face UV mapping exceeds decode budget",
                            None,
                        );
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn parse_materials_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "materials section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp materials section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "materials") {
            if tag != TAG_MATERIAL_SECTION {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "material section") {
                match lt {
                    TAG_MATERIAL_LIST => {
                        while let Some((mt, mval)) = self.next_tlv(&mut list, "material list") {
                            if mt == TAG_MATERIAL {
                                // discarded-value: parsed material is pushed directly into model.materials
                                let _ = self.parse_material(ctx, mval, add_depth(depth, 3)?)?;
                            }
                        }
                    }
                    TAG_MATERIAL_ACTIVE => {
                        // Active material is transient editor UI state; skip its reference.
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    pub(super) fn parse_material(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<MaterialIdx>, CodecError> {
        if !self.enter_tlv_depth(depth, "material") {
            return Ok(None);
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        let mut entity_owned = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "material") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) =
                        self.parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_MATERIAL_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp material name")
                    {
                        name = s;
                    }
                }
                0x32CA => {
                    entity_owned = Some(val.window().iter().any(|&b| b != 0));
                }
                0x32CB | 0x32CE => {}
                0x32CD => {
                    if !is_all_zero(val.window()) {
                        self.note_unmapped("mat", tag);
                    }
                }
                0x32CF => {
                    self.note_unmapped("mat", tag);
                }
                other => {
                    self.note_unmapped("mat", other);
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Material>()),
            1,
            "skp material",
        )?;
        let Some(idx) = MaterialIdx::from_usize(self.model.materials.len()) else {
            return Ok(None);
        };
        self.model.materials.push(Material {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            name,
            display_name: None,
            color: None,
            avg_color: None,
            kind: None,
            use_alpha: false,
            alpha: None,
            colorized: false,
            colorize_type: None,
            texture: None,
            entity_owned,
            xml: None,
            pbr: None,
            attr_dicts,
        });
        if eid != 0 {
            self.model.index_entity(eid, EntityRef::Material(idx));
        }
        Ok(Some(idx))
    }

    pub(super) fn parse_layers_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "layers section") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp layers section")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layers") {
            if tag != TAG_LAYER_SECTION {
                continue;
            }
            while let Some((lt, mut lval)) = self.next_tlv(&mut val, "layer section") {
                match lt {
                    TAG_LAYER_LIST => {
                        while let Some((et, eval)) = self.next_tlv(&mut lval, "layer list") {
                            if et == TAG_LAYER {
                                self.parse_layer(ctx, eval, add_depth(depth, 3)?)?;
                            }
                        }
                    }
                    TAG_LAYER_ACTIVE => self.pending_active_layer = read_var_le_u64(lval.window()),
                    TAG_LAYER_FOLDERS => {
                        while let Some((ft, fval)) = self.next_tlv(&mut lval, "layer folders") {
                            if ft == TAG_LAYER_FOLDER {
                                // discarded-value: parsed folder is pushed directly into model.layer_folders
                                let _ =
                                    self.parse_layer_folder(ctx, fval, None, add_depth(depth, 3)?)?;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_layer(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "layer") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        let mut hidden = false;
        let mut material_idx: Option<MaterialIdx> = None;
        let mut line_style_id: Option<u64> = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layer") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, attrs) =
                        self.parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?;
                    eid = id;
                    attr_dicts = attrs;
                }
                TAG_LAYER_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp layer name")
                    {
                        name = s;
                    }
                }
                TAG_LAYER_HIDDEN => hidden = val.window().first().is_some_and(|&b| b != 0),
                TAG_LAYER_MATERIAL => {
                    while let Some((mt, mval)) = self.next_tlv(&mut val, "layer material") {
                        if mt == TAG_MATERIAL {
                            material_idx = self.parse_material(ctx, mval, add_depth(depth, 2)?)?;
                        }
                    }
                }
                TAG_LAYER_LINESTYLE => line_style_id = read_var_le_u64(val.window()),
                0x3C90 => {
                    if !is_all_zero(val.window()) {
                        self.note_unmapped("layer", tag);
                    }
                }
                other => {
                    self.note_unmapped("layer", other);
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Layer>()), 1, "skp layer")?;
        let Some(idx) = LayerIdx::from_usize(self.model.layers.len()) else {
            return Ok(());
        };
        self.model.layers.push(Layer {
            entity_id: eid,
            persistent_id: NonZeroU64::new(eid),
            name,
            visible: !hidden,
            color: None,
            material: material_idx,
            line_style: None,
            folder: None,
            attr_dicts,
        });
        if eid != 0 {
            self.model.index_entity(eid, EntityRef::Layer(idx));
        }
        self.pending_layers.push(PendingLayerRefs {
            layer: idx,
            line_style_id,
            material_idx,
        });
        Ok(())
    }

    fn parse_layer_folder(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        parent: Option<LayerFolderIdx>,
        depth: usize,
    ) -> Result<Option<LayerFolderIdx>, CodecError> {
        if !self.enter_tlv_depth(depth, "layer folder") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp layer folder")?;
        if ctx
            .admit_optional(
                u64_from_index(size_of::<LayerFolder>()),
                1,
                "skp layer folder",
            )
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "layer folder exceeds decode budget",
                None,
            );
            return Ok(None);
        }
        let Some(idx) = LayerFolderIdx::from_usize(self.model.layer_folders.len()) else {
            return Ok(None);
        };
        self.model.layer_folders.push(LayerFolder {
            entity_id: 0,
            persistent_id: None,
            name: String::new(),
            visible: true,
            parent,
            layers: Vec::new(),
        });
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "layer folder") {
            match tag {
                TAG_ENTITY_BASE => {
                    let (id, _) = self.parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?;
                    if id != 0 {
                        self.model.layer_folders[idx.index()].entity_id = id;
                        self.model.layer_folders[idx.index()].persistent_id = NonZeroU64::new(id);
                        self.model.index_entity(id, EntityRef::LayerFolder(idx));
                    }
                }
                TAG_LAYER_FOLDER_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp folder name")
                    {
                        self.model.layer_folders[idx.index()].name = s;
                    }
                }
                TAG_LAYER_FOLDER_VIS => {
                    let hidden = val.window().first().is_some_and(|&b| b != 0);
                    self.model.layer_folders[idx.index()].visible = !hidden;
                }
                TAG_LAYER_FOLDER_SUBS => {
                    while let Some((st, sval)) = self.next_tlv(&mut val, "layer folder subs") {
                        if st == TAG_LAYER_FOLDER {
                            // discarded-value: child folder records its own parent index
                            let _ = self.parse_layer_folder(
                                ctx,
                                sval,
                                Some(idx),
                                add_depth(depth, 2)?,
                            )?;
                        }
                    }
                }
                TAG_LAYER_FOLDER_ITEMS => {
                    let ids = read_len_prefixed_id_list_charged(
                        ctx,
                        val.window(),
                        &mut self.model,
                        "layer folder items",
                    );
                    if !ids.is_empty() {
                        self.pending_layer_folders.push((idx, ids));
                    }
                }
                0x3E85 => {
                    if !is_all_zero(val.window()) {
                        self.note_unmapped("folder", tag);
                    }
                }
                other => {
                    self.note_unmapped("folder", other);
                }
            }
        }
        Ok(Some(idx))
    }

    pub(super) fn parse_line_styles_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "line styles") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp line styles")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "line styles") {
            if tag != TAG_LINESTYLE_MGR {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "line style mgr") {
                if lt != TAG_LINESTYLE_LIST {
                    continue;
                }
                while let Some((st, mut sval)) = self.next_tlv(&mut list, "line style list") {
                    if st != TAG_LINESTYLE {
                        continue;
                    }
                    let mut eid = 0_u64;
                    let mut name = String::new();
                    let mut pattern = String::new();
                    let mut width_scale = None;
                    let mut length_scale = None;
                    let mut line_type = None;
                    let mut user_flag = false;
                    while let Some((ft, fval)) = self.next_tlv(&mut sval, "line style") {
                        let bytes = fval.window();
                        match ft {
                            TAG_ENTITY_BASE => {
                                eid = self
                                    .parse_entity_base(ctx, fval, add_depth(depth, 4)?, None)?
                                    .0;
                            }
                            TAG_LINESTYLE_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bytes,
                                    &mut self.model,
                                    "skp line style name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_LINESTYLE_PATTERN => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bytes,
                                    &mut self.model,
                                    "skp line style pattern",
                                ) {
                                    pattern = s;
                                }
                            }
                            TAG_LINESTYLE_WIDTH_SCALE => {
                                width_scale = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            TAG_LINESTYLE_LENGTH_SCALE => {
                                length_scale = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            TAG_LINESTYLE_TYPE => line_type = read_u32_exact(bytes),
                            TAG_LINESTYLE_USER_FLAG => {
                                user_flag = bytes.first().is_some_and(|&b| b != 0);
                            }
                            _ => {}
                        }
                    }
                    if ctx
                        .admit_optional(u64_from_index(size_of::<LineStyle>()), 1, "skp line style")
                        .is_err()
                    {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "line style exceeds decode budget",
                            (eid != 0).then_some(eid),
                        );
                        continue;
                    }
                    if let Some(idx) = LineStyleIdx::from_usize(self.model.line_styles.len()) {
                        self.model.line_styles.push(LineStyle {
                            entity_id: eid,
                            persistent_id: NonZeroU64::new(eid),
                            name,
                            pattern,
                            width_scale,
                            length_scale,
                            line_type,
                            user_flag,
                        });
                        if eid != 0 {
                            self.model.index_entity(eid, EntityRef::LineStyle(idx));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn parse_rendering_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<RenderingOptions>, CodecError> {
        if !self.enter_tlv_depth(depth, "rendering options") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "rendering") {
            if tag != TAG_RO_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp rendering options")?;
            let mut ro = RenderingOptions::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "rendering fields") {
                let bytes = fval.window();
                match ft {
                    TAG_RO_RENDER_MODE => ro.render_mode = read_u32_exact(bytes),
                    TAG_RO_EDGE_DISPLAY_MODE => ro.edge_display_mode = read_u32_exact(bytes),
                    TAG_RO_DISPLAY_COLOR_BY_LAYER => {
                        ro.display_color_by_layer = bytes.first().map(|&b| b != 0);
                    }
                    TAG_RO_EDGE_COLOR_MODE => ro.edge_color_mode = read_u32_exact(bytes),
                    TAG_RO_BACKGROUND_COLOR => {
                        ro.background_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_FACE_FRONT_COLOR => {
                        ro.face_front_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_FACE_BACK_COLOR => {
                        ro.face_back_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_DISPLAY_FOG => ro.display_fog = bytes.first().map(|&b| b != 0),
                    TAG_RO_FOG_COLOR => ro.fog_color = read_u32_exact(bytes).map(unpack_abgr_u32),
                    TAG_RO_SKY_COLOR => ro.sky_color = read_u32_exact(bytes).map(unpack_abgr_u32),
                    TAG_RO_HORIZON_COLOR => {
                        ro.horizon_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_GROUND_COLOR => {
                        ro.ground_color = read_u32_exact(bytes).map(unpack_abgr_u32);
                    }
                    TAG_RO_DRAW_HIDDEN_GEOMETRY => {
                        ro.draw_hidden_geometry = bytes.first().map(|&b| b != 0);
                    }
                    TAG_RO_DRAW_HIDDEN_OBJECTS => {
                        ro.draw_hidden_objects = bytes.first().map(|&b| b != 0);
                    }
                    other => {
                        self.note_unmapped_ro(other);
                    }
                }
            }
            return Ok(Some(ro));
        }
        Ok(None)
    }

    pub(super) fn parse_styles_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "styles") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp styles")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "styles") {
            if tag != TAG_STYLE_MGR {
                continue;
            }
            while let Some((st, sval)) = self.next_tlv(&mut val, "style mgr") {
                match st {
                    TAG_STYLE_LIST => {
                        let mut list = sval;
                        while let Some((et, eval)) = self.next_tlv(&mut list, "style list") {
                            if et == TAG_STYLE {
                                self.parse_style(ctx, eval, add_depth(depth, 3)?)?;
                            }
                        }
                    }
                    TAG_STYLE_SELECTED => {
                        self.pending_selected_style = read_var_le_u64(sval.window());
                    }
                    TAG_STYLE_WORKING => {
                        let mut wrap = sval;
                        while let Some((wt, mut wval)) = self.next_tlv(&mut wrap, "style working") {
                            if wt == TAG_STYLE {
                                while let Some((ft, fval)) =
                                    self.next_tlv(&mut wval, "style working body")
                                {
                                    if ft == TAG_STYLE_NAME {
                                        if let Some(s) = read_utf8_charged(
                                            ctx,
                                            fval.window(),
                                            &mut self.model,
                                            "skp working style name",
                                        ) {
                                            if !s.is_empty() {
                                                self.working_style_name = Some(s);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    // Editor dirty flag (`style_changed`), omitted without loss.
                    0x697C => {}
                    other => {
                        self.note_unmapped("sty_sec", other);
                    }
                }
            }
        }
        Ok(())
    }

    fn parse_style(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "style") {
            return Ok(());
        }
        let mut eid = 0_u64;
        let mut guid = None;
        let mut path = None;
        let mut name = String::new();
        let mut description = String::new();
        while let Some((tag, val)) = self.next_tlv(&mut payload, "style") {
            let bytes = val.window();
            match tag {
                TAG_ENTITY_BASE => {
                    eid = self
                        .parse_entity_base(ctx, val, add_depth(depth, 1)?, None)?
                        .0;
                }
                TAG_STYLE_GUID => guid = read_guid_16(bytes),
                TAG_STYLE_PATH => {
                    path = read_utf8_charged(ctx, bytes, &mut self.model, "skp style path")
                        .filter(|s| !s.is_empty());
                }
                TAG_STYLE_NAME => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp style name")
                    {
                        name = s;
                    }
                }
                TAG_STYLE_DESC => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp style desc")
                    {
                        description = s;
                    }
                }
                _ => {}
            }
        }
        if ctx
            .admit_optional(u64_from_index(size_of::<Style>()), 1, "skp style")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "style exceeds decode budget",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        }
        if let Some(idx) = StyleIdx::from_usize(self.model.styles.len()) {
            self.model.styles.push(Style {
                entity_id: eid,
                persistent_id: NonZeroU64::new(eid),
                guid,
                name,
                description,
                path,
                member_path: None,
                xml: None,
                properties: BTreeMap::new(),
            });
            if eid != 0 {
                self.model.index_entity(eid, EntityRef::Style(idx));
            }
        }
        Ok(())
    }
}
