// SPDX-License-Identifier: Apache-2.0
//! Camera, rendering options, shadow info, font, dimension, text, and scene readers for classic `CArchive`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::assemble_u32_le;
use cadmpeg_core::decode::u64_from_index;

use crate::classic::objects::{
    RawCamera, RawConnBlock, RawObject, RawRenderingOptions, RawShadowInfo,
};

use super::{
    read_f64_at, read_f64_opt, read_u32_at, read_vec3_at, Archive, ConnSlot, ObjFrame,
    PreambleNext, SlotTarget, WalkError,
};

impl Archive<'_, '_> {
    pub(in crate::classic) fn read_inline_v3_camera(&mut self) -> Result<RawCamera, WalkError> {
        let eye = self.vec3()?;
        // Inline version-3 cameras store a unit look direction instead of a target point.
        let dir = self.vec3()?;
        let target = [eye[0] + dir[0], eye[1] + dir[1], eye[2] + dir[2]];
        let up = self.vec3()?;
        let clip_near = self.f64()?;
        let clip_far = self.f64()?;
        let perspective = self.u8()? != 0;
        let fov_deg = self.f64()?;
        let ortho_height = self.f64()?;
        self.skip(24)?;
        Ok(RawCamera {
            eye,
            target,
            up,
            clip_near,
            clip_far,
            perspective,
            fov_deg,
            ortho_height,
            aspect_ratio: 0.0,
            fov_is_height: true,
            description: String::new(),
            image_width: None,
            is_2d: false,
            scale_2d: None,
            center_2d: None,
        })
    }

    pub(super) fn read_camera_body(&mut self) -> Result<RawCamera, WalkError> {
        let eye = self.vec3()?;
        let target = self.vec3()?;
        let up = self.vec3()?;
        let clip_near = self.f64()?;
        let clip_far = self.f64()?;
        let perspective = self.u8()? != 0;
        let fov_deg = self.f64()?;
        let ortho_height = self.f64()?;
        self.skip(24)?; // shift vec3
        let aspect_ratio = self.f64()?;
        let fov_is_height = self.u8()? != 0;
        self.skip(1)?; // trailing flag
        let description = self.cstring()?;
        let (image_width, is_2d, scale_2d, center_2d) =
            if self.schema_of("CCamera") >= 5 || self.major >= 6 {
                let image_width = self.f64()?;
                let is_2d = self.u8()? != 0;
                let scale_2d = self.f64()?;
                let center_2d = self.f64s::<2>()?;
                (Some(image_width), is_2d, Some(scale_2d), Some(center_2d))
            } else {
                self.skip(8)?;
                (None, false, None, None)
            };
        Ok(RawCamera {
            eye,
            target,
            up,
            clip_near,
            clip_far,
            perspective,
            fov_deg,
            ortho_height,
            aspect_ratio,
            fov_is_height,
            description,
            image_width,
            is_2d,
            scale_2d,
            center_2d,
        })
    }

    pub(super) fn read_rendering_options_fields(
        &mut self,
    ) -> Result<RawRenderingOptions, WalkError> {
        let ro_ver = self.schema_of("CRenderingOptions");
        let saved = self.context_label.clone();
        self.context_label = format!("CRenderingOptions@v{ro_ver}");
        let result = (|| {
            let body_len = match ro_ver {
                22 => 125,
                25 => 129,
                28 => 144,
                32 => 179,
                35 => 187,
                36 => 206,
                37 => 211,
                38 => 212,
                39 => 213,
                _ => {
                    return self.fail(format!("unknown CRenderingOptions schema version {ro_ver}"))
                }
            };
            let body = self.take(body_len)?;
            let render_mode = body
                .get(0..4)
                .and_then(|s| s.try_into().ok())
                .map(assemble_u32_le);
            let display_color_by_layer = if self.major >= 4 && self.major < 6 {
                body.get(29).map(|b| *b != 0)
            } else {
                None
            };
            Ok(RawRenderingOptions {
                render_mode,
                display_color_by_layer,
            })
        })();
        self.context_label = saved;
        result
    }

    pub(in crate::classic) fn read_rendering_options_body(
        &mut self,
    ) -> Result<RawRenderingOptions, WalkError> {
        self.skip_inline_preamble()?;
        self.read_rendering_options_fields()
    }

    pub(super) fn read_shadow_info_fields(&mut self) -> Result<RawShadowInfo, WalkError> {
        let timestamp = self.u32()?;
        let daylight_savings = self.u8()? != 0;
        let city = self.cstring()?;
        let country = self.cstring()?;
        let longitude = self.f64()?;
        let latitude = self.f64()?;
        let tz_offset = self.f64()?;
        let north_vector = self.vec3()?;
        let flags = self.array::<4>()?;
        let light = self.u32()?;
        let dark = self.u32()?;
        let use_sun = self.u8()? != 0;
        Ok(RawShadowInfo {
            timestamp,
            daylight_savings,
            city,
            country,
            longitude,
            latitude,
            tz_offset,
            north_vector,
            flags,
            light,
            dark,
            use_sun,
        })
    }

    pub(in crate::classic) fn read_shadow_info_body(&mut self) -> Result<RawShadowInfo, WalkError> {
        self.skip_inline_preamble()?;
        self.read_shadow_info_fields()
    }

    pub(super) fn begin_conn_block(&mut self, slot: u32, which: ConnSlot) -> Result<(), WalkError> {
        let kind = self.u32()?;
        let four = self.u32()?;
        if four != 4 {
            return self.fail(format!(
                "expected connection block constant 4, got {four} (kind={kind})"
            ));
        }
        let params = self.vec3()?;
        if let Some(conn) = self.conn_mut(slot, which) {
            conn.kind = kind;
            conn.params = params;
        }
        self.push_frame(ObjFrame::ConnAfterTarget { slot, which })?;
        // discarded-value: read_entity_ref_maybe_inline assigns the resolved ref to ConnTarget
        let _ = self.read_entity_ref_maybe_inline(SlotTarget::ConnTarget(slot, which))?;
        Ok(())
    }

    pub(super) fn conn_mut(&mut self, slot: u32, which: ConnSlot) -> Option<&mut RawConnBlock> {
        match (self.obj_mut(slot), which) {
            (Some(RawObject::DimensionLinear { c1, .. }), ConnSlot::Dim1) => Some(c1),
            (Some(RawObject::DimensionLinear { c2, .. }), ConnSlot::Dim2) => Some(c2),
            (Some(RawObject::Text { conn, .. }), ConnSlot::Text) => Some(conn),
            _ => None,
        }
    }

    pub(super) fn step_scene_frame(&mut self, frame: &ObjFrame) -> Result<(), WalkError> {
        match *frame {
            ObjFrame::DimAfterDraw { slot } => {
                let text = self.cstring()?;
                if let Some(RawObject::DimensionLinear { text: t, .. }) = self.obj_mut(slot) {
                    *t = text;
                }
                if self.schema_of("CDimensionLinear") >= 6 || self.major >= 6 {
                    self.push_frame(ObjFrame::DimAfterFont { slot })?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CSkFont"),
                        target: SlotTarget::DimFont(slot),
                    })?;
                } else {
                    self.push_frame(ObjFrame::DimConn1 { slot })?;
                }
                Ok(())
            }
            ObjFrame::DimAfterFont { slot } => {
                self.skip(5)?;
                self.push_frame(ObjFrame::DimConn1 { slot })?;
                Ok(())
            }
            ObjFrame::DimConn1 { slot } => {
                self.push_frame(ObjFrame::DimConn2 { slot })?;
                self.begin_conn_block(slot, ConnSlot::Dim1)
            }
            ObjFrame::DimConn2 { slot } => {
                self.push_frame(ObjFrame::DimTail { slot })?;
                self.begin_conn_block(slot, ConnSlot::Dim2)
            }
            ObjFrame::DimTail { slot } => {
                let plen = if self.schema_of("CDimensionLinear") >= 6 || self.major >= 6 {
                    72
                } else {
                    68
                };
                let pl = self.take(plen)?;
                let normal = read_vec3_at(pl, 0)?;
                let plane_x = read_vec3_at(pl, 24)?;
                let axis = read_u32_at(pl, 48)?;
                let offset = read_f64_at(pl, 52)?;
                if let Some(RawObject::DimensionLinear {
                    normal: n,
                    plane_x: px,
                    axis: ax,
                    offset: off,
                    ..
                }) = self.obj_mut(slot)
                {
                    *n = normal;
                    *px = plane_x;
                    *ax = axis;
                    *off = offset;
                }
                Ok(())
            }
            ObjFrame::DimRadAfterDraw { slot } => {
                let text = self.cstring()?;
                if let Some(RawObject::DimensionRadial { text: t, .. }) = self.obj_mut(slot) {
                    *t = text;
                }
                // CDimensionRadial stays at schema 2 across v3-v20 and inherits its
                // font+5B header layout from CDimensionLinear schema 6+ (major 6+).
                if self.schema_of("CDimensionLinear") >= 6 || self.major >= 6 {
                    self.push_frame(ObjFrame::DimRadTail { slot })?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CSkFont"),
                        target: SlotTarget::DimRadFont(slot),
                    })?;
                } else {
                    self.push_frame(ObjFrame::DimRadTail { slot })?;
                }
                Ok(())
            }
            ObjFrame::DimRadTail { slot } => {
                if self.major >= 6 {
                    self.skip(5)?;
                }
                let curve_slot = self.read_entity_ref_non_inline()?;
                let leader = self.f64s::<2>()?;
                let is_diameter = self.u8()? != 0;
                if let Some(RawObject::DimensionRadial {
                    curve_slot: cs,
                    leader: l,
                    is_diameter: d,
                    ..
                }) = self.obj_mut(slot)
                {
                    *cs = curve_slot;
                    *l = leader;
                    *d = is_diameter;
                }
                Ok(())
            }
            ObjFrame::PageAfterBgImage { read_png_flags } => {
                if read_png_flags {
                    self.skip(1)?;
                    let has_png = self.u8()?;
                    if has_png != 0 {
                        self.skip(1)?;
                        let png_len = self.u32()?;
                        let len = self.check_count(png_len, 1, "CViewPage PNG")?;
                        self.skip(len)?;
                        if len > 0 {
                            self.add_skipped(|s| &mut s.scene_thumbnails, 1)?;
                        }
                    }
                }
                Ok(())
            }
            ObjFrame::TextAfterDraw { slot } => {
                self.push_frame(ObjFrame::TextAfterFont { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CSkFont"),
                    target: SlotTarget::TextFont(slot),
                })?;
                Ok(())
            }
            ObjFrame::TextAfterFont { slot } => {
                let screen = self.f64s::<2>()?;
                if let Some(RawObject::Text { screen: sc, .. }) = self.obj_mut(slot) {
                    *sc = screen;
                }
                self.push_frame(ObjFrame::TextTail { slot })?;
                self.begin_conn_block(slot, ConnSlot::Text)
            }
            ObjFrame::TextTail { slot } => {
                let tail = self.array::<63>()?;
                let leader = read_vec3_at(&tail, 0)?;
                let view_normal = read_vec3_at(&tail, 24)?;
                let leader_type = read_u32_at(&tail, 48)?;
                let arrow_type = read_u32_at(&tail, 58)?;
                let display_leader = tail[62] != 0;
                let text = self.cstring()?;
                self.skip(5)?;
                if let Some(RawObject::Text {
                    leader: l,
                    view_normal: vn,
                    leader_type: lt,
                    arrow_type: at,
                    display_leader: dl,
                    text: t,
                    ..
                }) = self.obj_mut(slot)
                {
                    *l = leader;
                    *vn = view_normal;
                    *lt = leader_type;
                    *at = arrow_type;
                    *dl = display_leader;
                    *t = text;
                }
                Ok(())
            }
            ObjFrame::ConnAfterTarget { slot, which } => {
                let extra = self.read_entity_ref_non_inline()?;
                if let Some(conn) = self.conn_mut(slot, which) {
                    conn.extra_slot = extra;
                }
                let n1 = self.u32()?;
                self.check_count(n1, 2, "connection path1")?;
                if matches!(which, ConnSlot::Text) && n1 > 0 {
                    self.add_skipped(|s| &mut s.text_path1, u64::from(n1))?;
                }
                self.push_frame(ObjFrame::ConnPathLoop {
                    slot,
                    which,
                    is_second: true,
                    remaining: 0,
                })?;
                if n1 > 0 {
                    self.push_frame(ObjFrame::ConnPathLoop {
                        slot,
                        which,
                        is_second: false,
                        remaining: n1,
                    })?;
                }
                Ok(())
            }
            ObjFrame::ConnPathLoop {
                slot,
                which,
                is_second,
                remaining,
            } => {
                if is_second && remaining == 0 {
                    let n2 = self.u32()?;
                    self.check_count(n2, 2, "connection path2")?;
                    if n2 > 0 {
                        self.add_skipped(|s| &mut s.conn_path2, u64::from(n2))?;
                        self.push_frame(ObjFrame::ConnPathLoop {
                            slot,
                            which,
                            is_second: true,
                            remaining: n2,
                        })?;
                    }
                    return Ok(());
                }
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::ConnPathLoop {
                            slot,
                            which,
                            is_second,
                            remaining: next_remaining,
                        })?;
                    }
                }
                let target = if is_second {
                    SlotTarget::ConnPath2(slot, which)
                } else {
                    SlotTarget::ConnPath1(slot, which)
                };
                // discarded-value: read_entity_ref_maybe_inline assigns the resolved ref to `target`
                let _ = self.read_entity_ref_maybe_inline(target)?;
                Ok(())
            }
            ObjFrame::PageAfterFlags { slot, flags } => {
                self.push_frame(ObjFrame::PageAfterRo { slot, flags })?;
                if (flags & 0x02) != 0 && self.has_entity_preamble() {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CAttributeContainer"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            ObjFrame::PageAfterRo { slot, flags } => {
                if (flags & 0x02) != 0 {
                    if self.has_entity_preamble() && self.has_pid() {
                        self.skip_pid()?;
                    }
                    let ro = self.read_rendering_options_fields()?;
                    if let Some(RawObject::ViewPage {
                        rendering_options, ..
                    }) = self.obj_mut(slot)
                    {
                        *rendering_options = Some(ro);
                    }
                    self.push_frame(ObjFrame::PageAfterStyle { slot, flags })?;
                    if self.major >= 6 {
                        self.push_frame(ObjFrame::WaitObject {
                            expect: Some("CSkpStyle"),
                            target: SlotTarget::PageStyle(slot),
                        })?;
                    }
                    return Ok(());
                }
                self.push_frame(ObjFrame::PageAfterStyle { slot, flags })
            }
            ObjFrame::PageAfterStyle { slot, flags } => {
                self.push_frame(ObjFrame::PageAfterShadow { slot, flags })?;
                if (flags & 0x04) != 0 && self.has_entity_preamble() {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CAttributeContainer"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            ObjFrame::PageAfterShadow { slot, flags } => {
                if (flags & 0x04) != 0 {
                    if self.has_entity_preamble() && self.has_pid() {
                        self.skip_pid()?;
                    }
                    let sh = self.read_shadow_info_fields()?;
                    self.skip(1)?;
                    if let Some(RawObject::ViewPage { shadow_info, .. }) = self.obj_mut(slot) {
                        *shadow_info = Some(sh);
                    }
                }
                self.push_frame(ObjFrame::PageAfterAxes { slot, flags })?;
                if (flags & 0x08) != 0 && self.has_entity_preamble() {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CAttributeContainer"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            ObjFrame::PageAfterAxes { slot, flags } => {
                if (flags & 0x08) != 0 {
                    if self.has_entity_preamble() && self.has_pid() {
                        self.skip_pid()?;
                    }
                    self.skip(if self.major >= 5 { 107 } else { 106 })?;
                    self.add_skipped(|s| &mut s.scene_axes, 1)?;
                }
                let hidden_entities = if (flags & 0x10) != 0 {
                    self.read_entity_ref_vec("CViewPage hidden entities")?
                } else {
                    Vec::new()
                };
                let hidden_layers = if (flags & 0x20) != 0 {
                    self.read_entity_ref_vec("CViewPage hidden layers")?
                } else {
                    Vec::new()
                };
                let active_sections = if (flags & 0x40) != 0 {
                    self.read_entity_ref_vec("CViewPage active sections")?
                } else {
                    Vec::new()
                };
                if let Some(extra) = active_sections.len().checked_sub(1) {
                    if extra > 0 {
                        self.add_skipped(
                            |s| &mut s.scene_extra_active_sections,
                            u64_from_index(extra),
                        )?;
                    }
                }
                let (transition_time, delay_time, include_in_animation) = if self.major >= 6 {
                    let tr = self.array::<17>()?;
                    self.push_frame(ObjFrame::PageAfterBgImage {
                        read_png_flags: self.major >= 8,
                    })?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CBackgroundImage"),
                        target: SlotTarget::Ignore,
                    })?;
                    (read_f64_opt(&tr, 1), read_f64_opt(&tr, 9), tr[0] != 0)
                } else if self.major >= 4 {
                    let tr = self.array::<18>()?;
                    (read_f64_opt(&tr, 2), read_f64_opt(&tr, 10), tr[0] != 0)
                } else {
                    let tr = self.array::<2>()?;
                    (None, None, tr[0] != 0)
                };
                if let Some(RawObject::ViewPage {
                    hidden_entities: he,
                    hidden_layers: hl,
                    active_sections: ase,
                    transition_time: tt,
                    delay_time: dt,
                    include_in_animation: inc,
                    ..
                }) = self.obj_mut(slot)
                {
                    *he = hidden_entities;
                    *hl = hidden_layers;
                    *ase = active_sections;
                    *tt = transition_time;
                    *dt = delay_time;
                    *inc = include_in_animation;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn after_preamble_scene(
        &mut self,
        slot: u32,
        next: PreambleNext,
    ) -> Result<(), WalkError> {
        match next {
            PreambleNext::SkFont => {
                let face = self.cstring()?;
                if self.schema_of("CSkFont") >= 1 || self.major >= 6 {
                    let flags = self.u16()?;
                    let point_size = self.u32()?;
                    let use_world_size = self.u8()? != 0;
                    let world_size = self.f64()?;
                    if let Some(RawObject::SkFont {
                        face: f,
                        bold,
                        italic,
                        point_size: ps,
                        use_world_size: uws,
                        world_size: ws,
                    }) = self.obj_mut(slot)
                    {
                        *f = face;
                        *bold = (flags & 1) != 0;
                        *italic = (flags & 2) != 0;
                        *ps = Some(point_size);
                        *uws = use_world_size;
                        *ws = Some(world_size);
                    }
                } else {
                    let tail = self.array::<6>()?;
                    if let Some(RawObject::SkFont {
                        face: f,
                        bold,
                        italic,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *f = face;
                        *bold = tail[0] != 0;
                        *italic = tail[1] != 0;
                    }
                }
                Ok(())
            }
            PreambleNext::DimensionLinear => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::DimensionLinear { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::DimAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::DimensionRadial => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::DimensionRadial { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::DimRadAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::Text => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::Text { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::TextAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::ViewPage => {
                let pname = self.cstring()?;
                let desc = self.cstring()?;
                let flags = self.u32()?;
                let inline_camera = if (flags & 0x01) != 0 && self.major < 4 {
                    Some(Box::new(self.read_inline_v3_camera()?))
                } else {
                    None
                };
                if let Some(RawObject::ViewPage {
                    name,
                    description,
                    flags: f,
                    inline_camera: ic,
                    ..
                }) = self.obj_mut(slot)
                {
                    *name = pname;
                    *description = desc;
                    *f = flags;
                    *ic = inline_camera;
                }
                self.push_frame(ObjFrame::PageAfterFlags { slot, flags })?;
                if (flags & 0x01) != 0 && self.major >= 4 {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CCamera"),
                        target: SlotTarget::PageCamera(slot),
                    })?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

pub(super) fn empty_conn() -> RawConnBlock {
    RawConnBlock {
        kind: 0,
        params: [0.0; 3],
        target_slot: None,
        extra_slot: None,
        path1: Vec::new(),
        path2: Vec::new(),
    }
}
