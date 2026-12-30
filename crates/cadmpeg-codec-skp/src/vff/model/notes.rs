// SPDX-License-Identifier: Apache-2.0
//! VFF annotations, fonts, cameras, axes, shadows, and scenes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::num::NonZeroU64;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::model::{
    Axes, Camera, DefIdx, DiagnosticKind, DimConnection, Dimension, DimensionKind, EntityRef, Font,
    FontIdx, Scene, SceneIdx, ShadowInfo, SkpModel, Span, Text,
};

use super::super::tags::{
    EMPTY_CONN_REF, TAG_AXES_CONTAINER, TAG_AXES_ORIGIN, TAG_AXES_X, TAG_AXES_Y, TAG_AXES_Z,
    TAG_CAMERA, TAG_CAMERA_ASPECT_RATIO, TAG_CAMERA_CENTER_2D_X, TAG_CAMERA_CENTER_2D_Y,
    TAG_CAMERA_CLIP_FAR, TAG_CAMERA_CLIP_NEAR, TAG_CAMERA_DESCRIPTION, TAG_CAMERA_EYE,
    TAG_CAMERA_FOV, TAG_CAMERA_FOV_IS_HEIGHT, TAG_CAMERA_HEIGHT, TAG_CAMERA_IMAGE_WIDTH,
    TAG_CAMERA_IS_2D, TAG_CAMERA_PERSPECTIVE, TAG_CAMERA_SCALE_2D, TAG_CAMERA_TARGET,
    TAG_CAMERA_UP, TAG_CONNECTION, TAG_CONNECTION_PATH, TAG_CONNECTION_POINT, TAG_CONNECTION_REF,
    TAG_CONNECTION_REF_A, TAG_CONNECTION_VERTEX, TAG_DIM_ALIGN_MODE, TAG_DIM_ARROW, TAG_DIM_END,
    TAG_DIM_HEAD, TAG_DIM_HEAD_ARROW, TAG_DIM_HEAD_FONT, TAG_DIM_HEAD_TEXT, TAG_DIM_NORMAL,
    TAG_DIM_OFFSET, TAG_DIM_RADIAL_ANGLE, TAG_DIM_RADIAL_IS_DIAMETER, TAG_DIM_RADIAL_OFFSET,
    TAG_DIM_RADIAL_TARGET, TAG_DIM_START, TAG_DIM_STYLE_CONTAINER, TAG_DIM_XAXIS, TAG_DRAWING,
    TAG_ENTITY_BASE, TAG_FONT, TAG_FONT_BOLD, TAG_FONT_ITALIC, TAG_FONT_LIST, TAG_FONT_MGR,
    TAG_FONT_NAME, TAG_FONT_POINT_SIZE, TAG_FONT_USE_WORLD_SIZE, TAG_FONT_WORLD_SIZE, TAG_PAGE,
    TAG_PAGE_ACTIVE, TAG_PAGE_ACTIVE_SECTIONS, TAG_PAGE_ANIMATION, TAG_PAGE_AXES, TAG_PAGE_BASE,
    TAG_PAGE_BASE_DESC, TAG_PAGE_BASE_NAME, TAG_PAGE_CAMERA, TAG_PAGE_DELAY, TAG_PAGE_FLAGS,
    TAG_PAGE_HIDDEN_ENTITIES, TAG_PAGE_HIDDEN_LAYERS, TAG_PAGE_ITEMS, TAG_PAGE_LIST,
    TAG_PAGE_NAME_FALLBACK, TAG_PAGE_RENDERING, TAG_PAGE_SHADOWS, TAG_PAGE_STYLE,
    TAG_PAGE_TRANSITION, TAG_SHADOW_CITY, TAG_SHADOW_CONTAINER, TAG_SHADOW_COUNTRY,
    TAG_SHADOW_DARK, TAG_SHADOW_DISPLAY, TAG_SHADOW_DISPLAY_NORTH, TAG_SHADOW_DST,
    TAG_SHADOW_EDGES_CAST, TAG_SHADOW_LATITUDE, TAG_SHADOW_LIGHT, TAG_SHADOW_LONGITUDE,
    TAG_SHADOW_NORTH_VEC, TAG_SHADOW_ON_ALL_FACES, TAG_SHADOW_ON_GROUND, TAG_SHADOW_SUN_SHADING,
    TAG_SHADOW_TIME, TAG_SHADOW_TZ_OFFSET, TAG_TEXT_ANCHOR, TAG_TEXT_ARROW, TAG_TEXT_FONT,
    TAG_TEXT_HAS_LEADER, TAG_TEXT_LEADER_TYPE, TAG_TEXT_SCREEN_X, TAG_TEXT_SCREEN_Y,
    TAG_TEXT_STRING, TAG_TEXT_STYLE_CONTAINER, TAG_TEXT_UP, TAG_TEXT_VECTOR,
};
use super::super::tlv::{
    is_all_zero, read_f64_array, read_len_prefixed_id_list_charged, read_u32_exact,
    read_utf8_charged, read_var_le_u64,
};

use super::{
    add_depth, DrawingHeader, PendingDimRefs, PendingSceneRefs, PendingTextRefs, VffBuilder,
};

type DimHead = (DrawingHeader, Option<String>, Option<u64>, Option<u32>);

impl VffBuilder {
    fn parse_connection(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<DimConnection, CodecError> {
        let mut out = DimConnection {
            point: [0.0; 3],
            target_entity_id: None,
            vertex_entity_id: None,
            instance_path: Vec::new(),
        };
        if !self.enter_tlv_depth(depth, "connection") {
            return Ok(out);
        }
        let _d = ctx.enter_nested("skp connection")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "connection") {
            if tag == TAG_CONNECTION {
                return self.parse_connection(ctx, val, add_depth(depth, 1)?);
            }
            match tag {
                TAG_CONNECTION_POINT => {
                    if let Some(pt) = read_f64_array::<3>(val.window()) {
                        out.point = pt;
                    }
                }
                TAG_CONNECTION_REF_A => {
                    while let Some((rt, mut rval)) = self.next_tlv(&mut val, "connection ref a") {
                        if rt != TAG_CONNECTION_REF {
                            continue;
                        }
                        while let Some((ft, fval)) = self.next_tlv(&mut rval, "connection ref") {
                            match ft {
                                TAG_CONNECTION_VERTEX => {
                                    out.vertex_entity_id = read_var_le_u64(fval.window());
                                    out.target_entity_id = out.vertex_entity_id;
                                }
                                TAG_CONNECTION_PATH => {
                                    out.instance_path = read_len_prefixed_id_list_charged(
                                        ctx,
                                        fval.window(),
                                        &mut self.model,
                                        "connection path",
                                    );
                                }
                                _ => {}
                            }
                        }
                    }
                }
                0x520C if val.window() != EMPTY_CONN_REF => self.note_unmapped("conn", tag),
                _ => {}
            }
        }
        Ok(out)
    }

    pub(super) fn parse_text(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "text") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut text = String::new();
        let mut anchor = [0.0; 3];
        let mut attached_entity_id: Option<u64> = None;
        let mut vector = [0.0; 3];
        let mut up: Option<[f64; 3]> = None;
        let mut screen_x: Option<f64> = None;
        let mut screen_y: Option<f64> = None;
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut leader_type: Option<u32> = None;
        let mut has_leader = false;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "text") {
            let bytes = val.window();
            match tag {
                TAG_DRAWING => {
                    hdr = self.parse_drawing_header(ctx, val, add_depth(depth, 1)?, None)?;
                }
                TAG_TEXT_STRING => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp text string")
                    {
                        text = s;
                    }
                }
                TAG_TEXT_SCREEN_X => screen_x = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_TEXT_SCREEN_Y => screen_y = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_TEXT_ANCHOR => {
                    let conn = self.parse_connection(ctx, val, add_depth(depth, 1)?)?;
                    anchor = conn.point;
                    attached_entity_id = conn.target_entity_id;
                }
                TAG_TEXT_VECTOR => {
                    if let Some(v) = read_f64_array::<3>(bytes) {
                        vector = v;
                    }
                }
                TAG_TEXT_UP => up = read_f64_array::<3>(bytes),
                TAG_TEXT_FONT => font_id = read_var_le_u64(bytes),
                TAG_TEXT_ARROW => arrow_type = read_u32_exact(bytes),
                TAG_TEXT_HAS_LEADER => has_leader = bytes.first().is_some_and(|&b| b != 0),
                TAG_TEXT_LEADER_TYPE => leader_type = read_u32_exact(bytes),
                0x55FF => {}
                0x55F6 | 0x55FB => {
                    self.note_unmapped("text", tag);
                }
                0x55F8 | 0x55FE => {
                    if !is_all_zero(bytes) {
                        self.note_unmapped("text", tag);
                    }
                }
                other => {
                    self.note_unmapped("text", other);
                }
            }
        }
        SkpModel::charge_batch(ctx, u64_from_index(size_of::<Text>()), 1, "skp text")?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.texts.len();
        def.texts.push(Text {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            body: text,
            anchor,
            vector,
            up,
            attached_entity_id,
            font: None,
            arrow_type,
            leader_type,
            has_leader,
            screen_position: match (screen_x, screen_y) {
                (Some(x), Some(y)) => Some([x, y]),
                _ => None,
            },
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(tidx) = crate::model::TextIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Text(def_idx, tidx));
        }
        self.pending_texts.push(PendingTextRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    fn parse_dim_head(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        context: &str,
    ) -> Result<DimHead, CodecError> {
        let mut hdr = DrawingHeader::default();
        let mut text = None;
        let mut font_id = None;
        let mut arrow_type = None;
        while let Some((ht, hval)) = self.next_tlv(&mut payload, context) {
            match ht {
                TAG_DRAWING => hdr = self.parse_drawing_header(ctx, hval, depth, None)?,
                TAG_DIM_HEAD_TEXT => {
                    text = read_utf8_charged(ctx, hval.window(), &mut self.model, "skp dim text")
                        .filter(|s| !s.is_empty());
                }
                TAG_DIM_HEAD_FONT => font_id = read_var_le_u64(hval.window()),
                TAG_DIM_HEAD_ARROW => arrow_type = read_u32_exact(hval.window()),
                _ => {}
            }
        }
        Ok((hdr, text, font_id, arrow_type))
    }

    pub(super) fn parse_dimension(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "dimension") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut text: Option<String> = None;
        let mut start = DimConnection {
            point: [0.0; 3],
            target_entity_id: None,
            vertex_entity_id: None,
            instance_path: Vec::new(),
        };
        let mut end: Option<DimConnection> = None;
        let mut normal: Option<[f64; 3]> = None;
        let mut x_axis: Option<[f64; 3]> = None;
        let mut offset: Option<f64> = None;
        let mut align_mode: Option<u32> = None;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "dimension") {
            let bytes = val.window();
            match tag {
                TAG_DIM_HEAD => {
                    (hdr, text, font_id, arrow_type) =
                        self.parse_dim_head(ctx, val, add_depth(depth, 2)?, "dimension head")?;
                }
                TAG_DIM_START => start = self.parse_connection(ctx, val, add_depth(depth, 1)?)?,
                TAG_DIM_END => end = Some(self.parse_connection(ctx, val, add_depth(depth, 1)?)?),
                TAG_DIM_NORMAL => normal = read_f64_array::<3>(bytes),
                TAG_DIM_XAXIS => x_axis = read_f64_array::<3>(bytes),
                TAG_DIM_OFFSET => offset = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_ALIGN_MODE => align_mode = read_u32_exact(bytes),
                TAG_DIM_ARROW => {
                    if arrow_type.is_none() {
                        arrow_type = read_u32_exact(bytes);
                    }
                }
                0x5BD3 => {
                    if !is_all_zero(bytes) {
                        self.note_unmapped("dim", tag);
                    }
                }
                other => {
                    self.note_unmapped("dim", other);
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Dimension>()),
            1,
            "skp dimension",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.dimensions.len();
        def.dimensions.push(Dimension {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            kind: DimensionKind::Linear,
            start,
            end,
            normal,
            x_axis,
            offset,
            radial_angle: None,
            text,
            arrow_type,
            align_mode,
            font: None,
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(didx) = crate::model::DimIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Dimension(def_idx, didx));
        }
        self.pending_dims.push(PendingDimRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    pub(super) fn parse_radial_dimension(
        &mut self,
        ctx: &DecodeContext<'_>,
        def_idx: DefIdx,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "radial dimension") {
            return Ok(());
        }
        let mut hdr = DrawingHeader::default();
        let mut font_id: Option<u64> = None;
        let mut arrow_type: Option<u32> = None;
        let mut text: Option<String> = None;
        let mut target_entity_id: Option<u64> = None;
        let mut offset: Option<f64> = None;
        let mut radial_angle: Option<f64> = None;
        let mut is_diameter = false;
        while let Some((tag, val)) = self.next_tlv(&mut payload, "radial dimension") {
            let bytes = val.window();
            match tag {
                TAG_DIM_HEAD => {
                    (hdr, text, font_id, arrow_type) = self.parse_dim_head(
                        ctx,
                        val,
                        add_depth(depth, 2)?,
                        "radial dimension head",
                    )?;
                }
                TAG_DIM_RADIAL_TARGET => target_entity_id = read_var_le_u64(bytes),
                TAG_DIM_RADIAL_ANGLE => radial_angle = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_RADIAL_OFFSET => offset = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_DIM_RADIAL_IS_DIAMETER => is_diameter = bytes.first().is_some_and(|&b| b != 0),
                other => {
                    self.note_unmapped("rdim", other);
                }
            }
        }
        SkpModel::charge_batch(
            ctx,
            u64_from_index(size_of::<Dimension>()),
            1,
            "skp radial dimension",
        )?;
        let def = &mut self.model.definitions[def_idx.index()];
        let idx = def.dimensions.len();
        def.dimensions.push(Dimension {
            entity_id: hdr.entity_id,
            persistent_id: NonZeroU64::new(hdr.entity_id),
            kind: if is_diameter {
                DimensionKind::Diameter
            } else {
                DimensionKind::Radial
            },
            start: DimConnection {
                point: [0.0; 3],
                target_entity_id,
                vertex_entity_id: None,
                instance_path: Vec::new(),
            },
            end: None,
            normal: None,
            x_axis: None,
            offset,
            radial_angle,
            text,
            arrow_type,
            align_mode: None,
            font: None,
            material: None,
            layer: None,
            flags: hdr.flags,
            attr_dicts: hdr.attr_dicts,
        });
        if let Some(didx) = crate::model::DimIdx::from_usize(idx) {
            self.model
                .index_entity(hdr.entity_id, EntityRef::Dimension(def_idx, didx));
        }
        self.pending_dims.push(PendingDimRefs {
            def: def_idx,
            idx,
            font_id,
            mat_id: hdr.mat_id,
            layer_id: hdr.layer_id,
        });
        Ok(())
    }

    pub(super) fn parse_fonts_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "fonts") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp fonts")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "fonts") {
            if tag != TAG_FONT_MGR {
                continue;
            }
            while let Some((lt, mut list)) = self.next_tlv(&mut val, "font mgr") {
                if lt != TAG_FONT_LIST {
                    continue;
                }
                while let Some((ft, mut fval)) = self.next_tlv(&mut list, "font list") {
                    if ft != TAG_FONT {
                        continue;
                    }
                    let mut eid = 0_u64;
                    let mut face_name = String::new();
                    let mut italic = false;
                    let mut bold = false;
                    let mut point_size = None;
                    let mut use_world_size = false;
                    let mut world_size = None;
                    while let Some((it, ival)) = self.next_tlv(&mut fval, "font") {
                        let bytes = ival.window();
                        match it {
                            TAG_ENTITY_BASE => {
                                eid = self
                                    .parse_entity_base(ctx, ival, add_depth(depth, 4)?, None)?
                                    .0;
                            }
                            TAG_FONT_NAME => {
                                if let Some(s) =
                                    read_utf8_charged(ctx, bytes, &mut self.model, "skp font name")
                                {
                                    face_name = s;
                                }
                            }
                            TAG_FONT_ITALIC => italic = bytes.first().is_some_and(|&b| b != 0),
                            TAG_FONT_BOLD => bold = bytes.first().is_some_and(|&b| b != 0),
                            TAG_FONT_POINT_SIZE => point_size = read_u32_exact(bytes),
                            TAG_FONT_USE_WORLD_SIZE => {
                                use_world_size = bytes.first().is_some_and(|&b| b != 0);
                            }
                            TAG_FONT_WORLD_SIZE => {
                                world_size = read_f64_array::<1>(bytes).map(|a| a[0]);
                            }
                            _ => {}
                        }
                    }
                    if ctx
                        .admit_optional(u64_from_index(size_of::<Font>()), 1, "skp font")
                        .is_err()
                    {
                        self.model.push_diagnostic(
                            DiagnosticKind::ResourceSkipped,
                            "font exceeds decode budget",
                            (eid != 0).then_some(eid),
                        );
                        continue;
                    }
                    if let Some(idx) = FontIdx::from_usize(self.model.fonts.len()) {
                        self.model.fonts.push(Font {
                            entity_id: eid,
                            face_name,
                            italic,
                            bold,
                            point_size,
                            use_world_size,
                            world_size,
                        });
                        if eid != 0 {
                            self.model.index_entity(eid, EntityRef::Font(idx));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn parse_text_style_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "text style") {
            return Ok(());
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "text style") {
            if tag != TAG_TEXT_STYLE_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp text style")?;
            while self.next_tlv(&mut val, "text style fields").is_some() {}
        }
        Ok(())
    }

    pub(super) fn parse_dim_style_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "dim style") {
            return Ok(());
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "dim style") {
            if tag != TAG_DIM_STYLE_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp dim style")?;
            while self.next_tlv(&mut val, "dim style fields").is_some() {}
        }
        Ok(())
    }

    pub(super) fn parse_camera_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<Camera>, CodecError> {
        if !self.enter_tlv_depth(depth, "camera") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "camera") {
            if tag != TAG_CAMERA {
                continue;
            }
            let _d = ctx.enter_nested("skp camera")?;
            let mut cam = Camera {
                eye: [0.0; 3],
                target: [0.0; 3],
                up: [0.0, 0.0, 1.0],
                perspective: true,
                fov_deg: None,
                height: None,
                aspect_ratio: None,
                fov_is_height: None,
                clip_near: None,
                clip_far: None,
                is_2d: false,
                scale_2d: None,
                center_2d: None,
                image_width: None,
                description: None,
            };
            let mut c2x = None;
            let mut c2y = None;
            while let Some((ft, fval)) = self.next_tlv(&mut val, "camera fields") {
                let bytes = fval.window();
                match ft {
                    TAG_CAMERA_EYE => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.eye = v;
                        }
                    }
                    TAG_CAMERA_TARGET => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.target = v;
                        }
                    }
                    TAG_CAMERA_UP => {
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            cam.up = v;
                        }
                    }
                    TAG_CAMERA_CLIP_NEAR => {
                        cam.clip_near = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_CLIP_FAR => cam.clip_far = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_PERSPECTIVE => {
                        cam.perspective = bytes.first().is_some_and(|&b| b != 0);
                    }
                    TAG_CAMERA_HEIGHT => cam.height = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_FOV => cam.fov_deg = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_ASPECT_RATIO => {
                        cam.aspect_ratio = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_FOV_IS_HEIGHT => {
                        cam.fov_is_height = bytes.first().map(|&b| b != 0);
                    }
                    TAG_CAMERA_DESCRIPTION => {
                        cam.description =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp camera desc")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_CAMERA_IMAGE_WIDTH => {
                        cam.image_width = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_CAMERA_IS_2D => cam.is_2d = bytes.first().is_some_and(|&b| b != 0),
                    TAG_CAMERA_SCALE_2D => cam.scale_2d = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_CENTER_2D_X => c2x = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_CAMERA_CENTER_2D_Y => c2y = read_f64_array::<1>(bytes).map(|a| a[0]),
                    _ => {}
                }
            }
            if let (Some(x), Some(y)) = (c2x, c2y) {
                cam.center_2d = Some([x, y]);
            }
            return Ok(Some(cam));
        }
        Ok(None)
    }

    pub(super) fn parse_axes_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<Axes>, CodecError> {
        if !self.enter_tlv_depth(depth, "axes") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "axes") {
            if tag != TAG_AXES_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp axes")?;
            let mut axes = Axes {
                origin: [0.0; 3],
                x: [1.0, 0.0, 0.0],
                y: [0.0, 1.0, 0.0],
                z: [0.0, 0.0, 1.0],
            };
            while let Some((ft, fval)) = self.next_tlv(&mut val, "axes fields") {
                if let Some(v) = read_f64_array::<3>(fval.window()) {
                    match ft {
                        TAG_AXES_ORIGIN => axes.origin = v,
                        TAG_AXES_X => axes.x = v,
                        TAG_AXES_Y => axes.y = v,
                        TAG_AXES_Z => axes.z = v,
                        _ => {}
                    }
                }
            }
            return Ok(Some(axes));
        }
        Ok(None)
    }

    pub(super) fn parse_shadows_wrapper(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<ShadowInfo>, CodecError> {
        if !self.enter_tlv_depth(depth, "shadows") {
            return Ok(None);
        }
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "shadows") {
            if tag != TAG_SHADOW_CONTAINER {
                continue;
            }
            let _d = ctx.enter_nested("skp shadows")?;
            let mut info = ShadowInfo::default();
            while let Some((ft, fval)) = self.next_tlv(&mut val, "shadow fields") {
                let bytes = fval.window();
                match ft {
                    TAG_SHADOW_TIME => info.shadow_time = read_u32_exact(bytes),
                    TAG_SHADOW_DST => info.daylight_savings = bytes.first().map(|&b| b != 0),
                    TAG_SHADOW_CITY => {
                        info.city =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp shadow city")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_SHADOW_COUNTRY => {
                        info.country =
                            read_utf8_charged(ctx, bytes, &mut self.model, "skp shadow country")
                                .filter(|s| !s.is_empty());
                    }
                    TAG_SHADOW_LONGITUDE => {
                        info.longitude = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_SHADOW_LATITUDE => info.latitude = read_f64_array::<1>(bytes).map(|a| a[0]),
                    TAG_SHADOW_TZ_OFFSET => {
                        info.tz_offset_hours = read_f64_array::<1>(bytes).map(|a| a[0]);
                    }
                    TAG_SHADOW_NORTH_VEC => {
                        const NORTH_VECTOR_XY_EPS: f64 = 1e-12;
                        if let Some(v) = read_f64_array::<3>(bytes) {
                            info.north_vector = Some(v);
                            let xy_len = libm::hypot(v[0], v[1]);
                            if v[0].is_finite()
                                && v[1].is_finite()
                                && xy_len.is_finite()
                                && xy_len > NORTH_VECTOR_XY_EPS
                            {
                                let mut deg = libm::atan2(v[0], v[1]).to_degrees();
                                if deg < 0.0 {
                                    deg += 360.0;
                                }
                                if deg >= 360.0 || deg == 0.0 {
                                    deg = 0.0;
                                }
                                info.north_angle_deg = Some(deg);
                            }
                        }
                    }
                    TAG_SHADOW_DISPLAY => info.display_shadows = bytes.first().map(|&b| b != 0),
                    TAG_SHADOW_DISPLAY_NORTH => {
                        info.display_north = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_ON_ALL_FACES => {
                        info.display_on_all_faces = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_ON_GROUND => {
                        info.display_on_ground_plane = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_EDGES_CAST => {
                        info.edges_cast_shadows = bytes.first().map(|&b| b != 0);
                    }
                    TAG_SHADOW_LIGHT => info.light = read_u32_exact(bytes),
                    TAG_SHADOW_DARK => info.dark = read_u32_exact(bytes),
                    TAG_SHADOW_SUN_SHADING => {
                        info.use_sun_for_all_shading = bytes.first().map(|&b| b != 0);
                    }
                    _ => {}
                }
            }
            return Ok(Some(info));
        }
        Ok(None)
    }

    pub(super) fn parse_pages_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "pages") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp pages")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "pages") {
            if tag != TAG_PAGE_LIST {
                continue;
            }
            while let Some((lt, mut items)) = self.next_tlv(&mut val, "page list") {
                match lt {
                    TAG_PAGE_ITEMS => {
                        while let Some((pt, pval)) = self.next_tlv(&mut items, "pages") {
                            if pt == TAG_PAGE {
                                self.parse_page(ctx, pval, add_depth(depth, 3)?)?;
                            }
                        }
                    }
                    TAG_PAGE_ACTIVE => {
                        self.pending_active_scene = read_var_le_u64(items.window());
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn parse_page(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "page") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp page")?;
        let mut eid = 0_u64;
        let mut attr_dicts = Span::EMPTY;
        let mut name = String::new();
        let mut name_fallback = String::new();
        let mut description = String::new();
        let mut flags = 0_u32;
        let mut camera = None;
        let mut shadows = None;
        let mut rendering_options = None;
        let mut axes = None;
        let mut style_id = None;
        let mut hidden_layer_ids = Vec::new();
        let mut hidden_entity_ids = Vec::new();
        let mut active_section_id = None;
        let mut include_in_animation = true;
        let mut transition_time = None;
        let mut delay_time = None;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "page") {
            let bytes = val.window();
            match tag {
                TAG_PAGE_BASE => {
                    while let Some((bt, bval)) = self.next_tlv(&mut val, "page base") {
                        match bt {
                            TAG_ENTITY_BASE => {
                                let (id, attrs) =
                                    self.parse_entity_base(ctx, bval, add_depth(depth, 2)?, None)?;
                                eid = id;
                                attr_dicts = attrs;
                            }
                            TAG_PAGE_BASE_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bval.window(),
                                    &mut self.model,
                                    "skp scene name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_PAGE_BASE_DESC => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    bval.window(),
                                    &mut self.model,
                                    "skp scene desc",
                                ) {
                                    description = s;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                TAG_PAGE_FLAGS => flags = read_u32_exact(bytes).unwrap_or(0),
                TAG_PAGE_CAMERA => {
                    camera = self.parse_camera_wrapper(ctx, val, add_depth(depth, 1)?)?;
                }
                TAG_PAGE_HIDDEN_LAYERS => {
                    hidden_layer_ids = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page hidden layers",
                    );
                }
                TAG_PAGE_STYLE => style_id = read_var_le_u64(bytes),
                TAG_PAGE_RENDERING => {
                    rendering_options =
                        self.parse_rendering_wrapper(ctx, val, add_depth(depth, 1)?)?;
                }
                TAG_PAGE_SHADOWS => {
                    shadows = self.parse_shadows_wrapper(ctx, val, add_depth(depth, 1)?)?;
                }
                TAG_PAGE_AXES => axes = self.parse_axes_wrapper(ctx, val, add_depth(depth, 1)?)?,
                TAG_PAGE_HIDDEN_ENTITIES => {
                    hidden_entity_ids = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page hidden entities",
                    );
                }
                TAG_PAGE_ANIMATION => {
                    include_in_animation = bytes.first().is_some_and(|&b| b != 0);
                }
                TAG_PAGE_NAME_FALLBACK => {
                    if let Some(s) =
                        read_utf8_charged(ctx, bytes, &mut self.model, "skp scene fallback name")
                    {
                        name_fallback = s;
                    }
                }
                TAG_PAGE_ACTIVE_SECTIONS => {
                    active_section_id = read_len_prefixed_id_list_charged(
                        ctx,
                        bytes,
                        &mut self.model,
                        "page active sections",
                    )
                    .into_iter()
                    .next();
                }
                TAG_PAGE_TRANSITION => transition_time = read_f64_array::<1>(bytes).map(|a| a[0]),
                TAG_PAGE_DELAY => delay_time = read_f64_array::<1>(bytes).map(|a| a[0]),
                0x7158 | 0x715C => {}
                0x7159 => {
                    if !bytes.is_empty() {
                        self.note_unmapped("page", tag);
                    }
                }
                0x7156 | 0x7157 | 0x715A | 0x715B => {
                    self.note_unmapped("page", tag);
                }
                other => {
                    self.note_unmapped("page", other);
                }
            }
        }
        if name.is_empty() {
            name = name_fallback;
        }
        if ctx
            .admit_optional(u64_from_index(size_of::<Scene>()), 1, "skp scene")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "scene exceeds decode budget",
                (eid != 0).then_some(eid),
            );
            return Ok(());
        }
        if let Some(idx) = SceneIdx::from_usize(self.model.scenes.len()) {
            self.model.scenes.push(Scene {
                entity_id: eid,
                persistent_id: NonZeroU64::new(eid),
                name,
                description,
                flags,
                camera,
                shadows,
                rendering_options,
                axes,
                style: None,
                hidden_layer_ids,
                hidden_entity_ids,
                active_section_id,
                include_in_animation,
                transition_time,
                delay_time,
                attr_dicts,
            });
            if eid != 0 {
                self.model.index_entity(eid, EntityRef::Scene(idx));
            }
            self.pending_scenes.push(PendingSceneRefs {
                scene: idx,
                style_id,
            });
        }
        Ok(())
    }
}
