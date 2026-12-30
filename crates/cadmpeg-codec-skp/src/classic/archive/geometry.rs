// SPDX-License-Identifier: Apache-2.0
//! Draw-base, mesh, curve, definition, instance, guide, and section readers for classic `CArchive`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_u16_le, assemble_u32_le};

use crate::classic::objects::{RawBehaviour, RawDrawBase, RawInstanceKind, RawObject, RawSlot};

use super::{Archive, LayerGroupDest, ObjFrame, PreambleNext, SlotTarget, WalkError};

impl Archive<'_, '_> {
    pub(super) fn read_draw_base_head(&mut self) -> Result<(RawDrawBase, bool), WalkError> {
        let mut draw = RawDrawBase::default();
        let raw = if self.major < 5 {
            let b = self.array::<7>()?;
            [b[0], b[1], b[2], b[3], b[4], b[5], b[6]]
        } else {
            let b = self.array::<8>()?;
            [b[0], b[1], b[2], b[3], b[4], b[5], b[6]]
        };
        let mat = assemble_u16_le([raw[0], raw[1]]);
        draw.material_slot = (mat != 0).then_some(u32::from(mat));
        draw.flags = crate::model::DrawFlags::default()
            .with(crate::model::DrawFlags::HIDDEN, raw[2] != 0)
            .with(crate::model::DrawFlags::CASTS_SHADOWS, raw[3] != 0)
            .with(crate::model::DrawFlags::RECEIVES_SHADOWS, raw[4] != 0)
            .with(crate::model::DrawFlags::SOFT, raw[5] != 0)
            .with(crate::model::DrawFlags::SMOOTH, raw[6] != 0);
        let next_tag = self.peek_u16()?;
        if self.is_layer_object_tag(next_tag) {
            return Ok((draw, true));
        }
        if next_tag == 0x7FFF {
            self.skip(2)?;
            let big = self.u32()?;
            if big != 0 {
                self.validate_obj_back_ref(big, None)?;
                draw.layer_slot = Some(big);
            }
            return Ok((draw, false));
        }
        let layer_ref = u32::from(self.u16()?);
        if layer_ref != 0 {
            self.validate_obj_back_ref(layer_ref, None)?;
            draw.layer_slot = Some(layer_ref);
        }
        Ok((draw, false))
    }

    pub(super) fn is_layer_object_tag(&self, tag: u16) -> bool {
        let layer_cs = self.class_slots.get("CLayer").copied();
        if tag == 0xFFFF {
            let unread = self.view.unread();
            if unread.len() >= 6 {
                let nlen = usize::from(assemble_u16_le([unread[4], unread[5]]));
                return 6_usize
                    .checked_add(nlen)
                    .is_some_and(|end| unread.get(6..end) == Some(b"CLayer"));
            }
            return false;
        }
        if tag == 0x7FFF {
            let unread = self.view.unread();
            if unread.len() >= 6 {
                let big = assemble_u32_le([unread[2], unread[3], unread[4], unread[5]]);
                if (big & 0x8000_0000) != 0 {
                    let cs = big & 0x7FFF_FFFF;
                    return matches!(self.slot(cs), Some(RawSlot::Class { name, .. }) if name == "CLayer");
                }
            }
            return false;
        }
        if (tag & 0x8000) != 0 {
            let cs = u32::from(tag & 0x7FFF);
            return layer_cs == Some(cs)
                || matches!(self.slot(cs), Some(RawSlot::Class { name, .. }) if name == "CLayer");
        }
        false
    }

    pub(super) fn push_def_entities(&mut self, slot: u32) -> Result<(), WalkError> {
        self.skip(4)?; // unknown word
        let ec = self.u32()?;
        self.check_count(ec, 2, "CComponentDefinition entity")?;
        self.push_frame(ObjFrame::DefAfterEntities { slot })?;
        if ec > 0 {
            self.push_frame(ObjFrame::DefEntities {
                slot,
                remaining: ec,
            })?;
        }
        Ok(())
    }

    pub(super) fn step_geometry_frame(&mut self, frame: &ObjFrame) -> Result<(), WalkError> {
        match *frame {
            ObjFrame::CurveBody { slot } => {
                self.skip(1)?; // flag
                let declared_segments = self.u32()?;
                if let Some(RawObject::Curve {
                    declared_segments: ds,
                    ..
                }) = self.obj_mut(slot)
                {
                    *ds = declared_segments;
                }
                Ok(())
            }
            ObjFrame::ArcCurveBody { slot } => {
                let hdr5 = self.array::<5>()?;
                let declared_segments = assemble_u32_le([hdr5[1], hdr5[2], hdr5[3], hdr5[4]]);
                let center = self.vec3()?;
                let normal = self.vec3()?;
                let x_axis = self.vec3()?;
                let start_angle = self.f64()?;
                let end_angle = self.f64()?;
                let y_axis = self.vec3()?;
                if let Some(RawObject::ArcCurve {
                    declared_segments: ds,
                    center: c,
                    normal: n,
                    x_axis: xa,
                    y_axis: ya,
                    start_angle: sa,
                    end_angle: ea,
                    ..
                }) = self.obj_mut(slot)
                {
                    *ds = declared_segments;
                    *c = center;
                    *n = normal;
                    *xa = x_axis;
                    *ya = y_axis;
                    *sa = start_angle;
                    *ea = end_angle;
                }
                Ok(())
            }
            ObjFrame::EdgeAfterDraw { slot } => {
                self.push_frame(ObjFrame::WaitObject {
                    expect: None,
                    target: SlotTarget::EdgeCurve(slot),
                })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CVertex"),
                    target: SlotTarget::EdgeV2(slot),
                })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CVertex"),
                    target: SlotTarget::EdgeV1(slot),
                })?;
                Ok(())
            }
            ObjFrame::EdgeUseAfterEdge { slot } => {
                let sense = self.u8()?;
                if let Some(RawObject::EdgeUse { reversed, .. }) = self.obj_mut(slot) {
                    *reversed = sense != 0;
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CLoop"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            ObjFrame::LoopUses { slot } => {
                if self.peek_u16()? == 0 {
                    self.skip(2)?;
                    return Ok(());
                }
                self.charge_entities(1, "classic loop edge use")?;
                self.push_frame(ObjFrame::LoopUses { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CEdgeUse"),
                    target: SlotTarget::LoopUse(slot),
                })?;
                Ok(())
            }
            ObjFrame::FaceAfterDraw { slot } => {
                let plane = self.f64s::<4>()?;
                let lcnt = self.u32()?;
                self.check_count(lcnt, 2, "CFace loop")?;
                if let Some(RawObject::Face { plane: dst, .. }) = self.obj_mut(slot) {
                    *dst = plane;
                }
                self.push_frame(ObjFrame::FaceTail { slot })?;
                if lcnt > 0 {
                    self.push_frame(ObjFrame::FaceLoops {
                        slot,
                        remaining: lcnt,
                    })?;
                }
                Ok(())
            }
            ObjFrame::FaceLoops { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::FaceLoops {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CLoop"),
                    target: SlotTarget::FaceLoop(slot),
                })?;
                Ok(())
            }
            ObjFrame::FaceTail { slot } => {
                let back_mat = self.read_entity_ref_non_inline()?;
                if let Some(RawObject::Face { back_material, .. }) = self.obj_mut(slot) {
                    *back_material = back_mat;
                }
                Ok(())
            }
            ObjFrame::DefAfterLayers { slot } => {
                self.push_frame(ObjFrame::DefAfterActiveLayer { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CLayer"),
                    target: SlotTarget::DefActiveLayer(slot),
                })?;
                Ok(())
            }
            ObjFrame::DefLayers { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::DefLayers {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CLayer"),
                    target: SlotTarget::DefLayer(slot),
                })?;
                Ok(())
            }
            ObjFrame::DefAfterActiveLayer { slot } => {
                if self.schema_of("CLayerManager") >= 7 {
                    self.push_frame(ObjFrame::DefAfterRootLayerGroup { slot })?;
                    self.push_frame(ObjFrame::LayerGroupBegin {
                        dest: LayerGroupDest::Ignore,
                    })?;
                    if self.has_entity_preamble() {
                        self.push_frame(ObjFrame::WaitObject {
                            expect: Some("CAttributeContainer"),
                            target: SlotTarget::Ignore,
                        })?;
                    }
                    return Ok(());
                }
                self.push_def_entities(slot)
            }
            ObjFrame::DefAfterRootLayerGroup { slot } => self.push_def_entities(slot),
            ObjFrame::DefEntities { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::DefEntities {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: None,
                    target: SlotTarget::DefEntity(slot),
                })?;
                Ok(())
            }
            ObjFrame::DefAfterEntities { slot } => {
                let rc = self.u32()?;
                self.check_count(rc, 2, "CComponentDefinition relationship")?;
                self.push_frame(ObjFrame::DefAfterRels { slot })?;
                if rc > 0 {
                    self.push_frame(ObjFrame::DefRels {
                        slot,
                        remaining: rc,
                    })?;
                }
                Ok(())
            }
            ObjFrame::DefRels { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::DefRels {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CRelationship"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            ObjFrame::DefAfterRels { slot } => {
                let active_section = self.read_entity_ref_non_inline()?;
                let guid = self.array::<16>()?;
                let name = self.cstring()?;
                let description = self.cstring()?;
                let path = self.cstring()?;
                let timestamp = self.u32()?;
                let beh_len = if self.major >= 17 {
                    39
                } else if self.major >= 7 {
                    38
                } else if self.major >= 4 {
                    34
                } else {
                    31
                };
                let beh_bytes = self.take(beh_len)?;
                let (behaviour, unverified_behaviour) = decode_behaviour(beh_bytes, self.major);
                if unverified_behaviour {
                    self.add_skipped(|s| &mut s.unverified_behaviour, 1)?;
                }
                let kind = self.u32()?;
                if let Some(RawObject::ComponentDefinition {
                    active_section: sec,
                    guid: g,
                    name: n,
                    description: d,
                    path: p,
                    timestamp: ts,
                    behaviour: b,
                    kind: k,
                    ..
                }) = self.obj_mut(slot)
                {
                    *sec = active_section;
                    *g = guid;
                    *n = name;
                    *d = description;
                    *p = path;
                    *ts = timestamp;
                    *b = behaviour;
                    *k = kind;
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CThumbnail"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            ObjFrame::InstAfterDraw { slot, kind } => {
                let expect = if kind == RawInstanceKind::Image {
                    None
                } else {
                    Some("CComponentDefinition")
                };
                self.push_frame(ObjFrame::InstTail { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect,
                    target: SlotTarget::InstDef(slot),
                })?;
                Ok(())
            }
            ObjFrame::InstTail { slot } => {
                let transform = self.f64s::<13>()?;
                let name = if self.major >= 5 || self.has_utf16_marker() {
                    let s = self.cstring()?;
                    (!s.is_empty()).then_some(s)
                } else {
                    None
                };
                let guid = if self.major >= 14 {
                    Some(self.array::<16>()?)
                } else {
                    None
                };
                if let Some(RawObject::Instance {
                    transform: xf,
                    name: nm,
                    guid: g,
                    ..
                }) = self.obj_mut(slot)
                {
                    *xf = transform;
                    *nm = name;
                    *g = guid;
                }
                Ok(())
            }
            ObjFrame::ConstructionLineAfterDraw { slot } => {
                let (point, direction, start_param, end_param, stipple) = if self.major < 4 {
                    let lp = self.f64s::<6>()?;
                    (
                        [lp[0], lp[1], lp[2]],
                        [lp[3], lp[4], lp[5]],
                        -1.0e30,
                        1.0e30,
                        None,
                    )
                } else {
                    let lp = self.f64s::<8>()?;
                    let tail = self.array::<4>()?;
                    let st = assemble_u16_le([tail[0], tail[1]]);
                    (
                        [lp[0], lp[1], lp[2]],
                        [lp[3], lp[4], lp[5]],
                        lp[6],
                        lp[7],
                        (st != 0).then_some(u32::from(st)),
                    )
                };
                if let Some(RawObject::ConstructionLine {
                    point: p,
                    direction: dir,
                    start_param: sp,
                    end_param: ep,
                    stipple: stp,
                    ..
                }) = self.obj_mut(slot)
                {
                    *p = point;
                    *dir = direction;
                    *sp = start_param;
                    *ep = end_param;
                    *stp = stipple;
                }
                Ok(())
            }
            ObjFrame::ConstructionPointAfterDraw { slot } => {
                let position = self.vec3()?;
                let from_position = self.vec3()?;
                let display_as_line = self.u8()? != 0;
                if let Some(RawObject::ConstructionPoint {
                    position: p,
                    from_position: fp,
                    display_as_line: dal,
                    ..
                }) = self.obj_mut(slot)
                {
                    *p = position;
                    *fp = from_position;
                    *dal = display_as_line;
                }
                Ok(())
            }
            ObjFrame::SectionPlaneAfterDraw { slot } => {
                let plane = self.f64s::<4>()?;
                let sname = if self.has_utf16_marker() {
                    self.cstring()?
                } else {
                    String::new()
                };
                let symbol = if self.has_utf16_marker() {
                    self.cstring()?
                } else {
                    String::new()
                };
                if let Some(RawObject::SectionPlane {
                    plane: pl,
                    name,
                    symbol: sym,
                    ..
                }) = self.obj_mut(slot)
                {
                    *pl = plane;
                    *name = sname;
                    *sym = symbol;
                }
                Ok(())
            }
            ObjFrame::Polyline3dAfterDraw => {
                let cnt = self.u32()?;
                let len = self.check_count(cnt, 24, "CPolyline3d points")?;
                let bytes = len.checked_mul(24).ok_or_else(|| WalkError::Stop {
                    offset: self.view.position(),
                    context: self.context_label.clone(),
                    reason: "CPolyline3d byte size overflow".to_owned(),
                })?;
                self.skip(bytes)
            }
            _ => Ok(()),
        }
    }

    pub(super) fn after_preamble_geometry(
        &mut self,
        slot: u32,
        next: PreambleNext,
    ) -> Result<(), WalkError> {
        match next {
            PreambleNext::Vertex => {
                let pos = self.vec3()?;
                if let Some(RawObject::Vertex { pos: dst, .. }) = self.obj_mut(slot) {
                    *dst = pos;
                }
                Ok(())
            }
            PreambleNext::Edge => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::Edge { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::EdgeAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::Curve => {
                self.push_frame(ObjFrame::CurveBody { slot })?;
                if self.major < 4 {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CEdge"),
                        target: SlotTarget::Ignore,
                    })?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CEdge"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            PreambleNext::ArcCurve => {
                self.push_frame(ObjFrame::ArcCurveBody { slot })?;
                if self.major < 4 {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CEdge"),
                        target: SlotTarget::Ignore,
                    })?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CEdge"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            PreambleNext::EdgeUse => {
                self.push_frame(ObjFrame::EdgeUseAfterEdge { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CEdge"),
                    target: SlotTarget::EdgeUseEdge(slot),
                })?;
                Ok(())
            }
            PreambleNext::Loop => {
                let flags = self.array::<2>()?;
                if let Some(RawObject::Loop { flags: dst, .. }) = self.obj_mut(slot) {
                    *dst = flags;
                }
                self.push_frame(ObjFrame::LoopUses { slot })
            }
            PreambleNext::Face => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::Face { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::FaceAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::Thumbnail => {
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CCamera"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            PreambleNext::ComponentDefinition => {
                let base_len = if self.major >= 17 {
                    22
                } else if self.major >= 5 {
                    20
                } else if self.major >= 4 {
                    19
                } else {
                    13
                };
                self.skip(base_len)?;
                let nl = self.u32()?;
                self.check_count(nl, 2, "CComponentDefinition layer")?;
                self.push_frame(ObjFrame::DefAfterLayers { slot })?;
                if nl > 0 {
                    self.push_frame(ObjFrame::DefLayers {
                        slot,
                        remaining: nl,
                    })?;
                }
                Ok(())
            }
            PreambleNext::Instance(kind) => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::Instance { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::InstAfterDraw { slot, kind })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::Relationship => {
                // discarded-value: CRelationship endpoint refs are validated against RawSlot::Obj and counted in skipped.relationships
                let _ = self.read_entity_ref_non_inline()?;
                // discarded-value: CRelationship endpoint refs are validated against RawSlot::Obj and counted in skipped.relationships
                let _ = self.read_entity_ref_non_inline()?;
                Ok(())
            }
            PreambleNext::ConstructionLine => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::ConstructionLine { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::ConstructionLineAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::ConstructionPoint => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::ConstructionPoint { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::ConstructionPointAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::SectionPlane => {
                let (draw, inline_layer) = self.read_draw_base_head()?;
                if let Some(RawObject::SectionPlane { draw: dst, .. }) = self.obj_mut(slot) {
                    *dst = draw;
                }
                self.push_frame(ObjFrame::SectionPlaneAfterDraw { slot })?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::DrawLayer(slot),
                    })?;
                }
                Ok(())
            }
            PreambleNext::Polyline3d => {
                let (_, inline_layer) = self.read_draw_base_head()?;
                self.push_frame(ObjFrame::Polyline3dAfterDraw)?;
                if inline_layer {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CLayer"),
                        target: SlotTarget::Ignore,
                    })?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Decodes `CComponentDefinition` behaviour bytes into [`RawBehaviour`] and
/// returns `true` when any unverified field (`is_2d`, `shadows_face_sun`, or
/// `no_scale_mask`) is nonzero.
pub(super) fn decode_behaviour(bytes: &[u8], major: u32) -> (RawBehaviour, bool) {
    let mut beh = crate::model::DefBehaviour::default();
    let (cuts_off, is_2d_off, face_me_off) = if major >= 17 {
        (28, 29, bytes.len().checked_sub(5))
    } else if major >= 7 {
        (27, 28, bytes.len().checked_sub(5))
    } else if major >= 4 {
        (27, 28, bytes.len().checked_sub(1))
    } else {
        (25, 26, None)
    };
    if let Some(&b) = bytes.get(cuts_off) {
        beh.set_cuts_opening(b != 0);
    }
    let is_2d = bytes.get(is_2d_off).is_some_and(|&b| b != 0);
    beh.set_is_2d(is_2d);
    let mut shadows_face_sun = false;
    if let Some(off) = face_me_off {
        if let Some(&face_me) = bytes.get(off) {
            beh.set_always_face_camera((face_me & 0x01) != 0);
            shadows_face_sun = (face_me & 0x02) != 0;
            beh.set_shadows_face_sun(shadows_face_sun);
        }
    }
    if major >= 7 {
        if let Some(start) = bytes.len().checked_sub(4) {
            if let Some(tail) = bytes.get(start..) {
                if let Ok(raw) = <[u8; 4]>::try_from(tail) {
                    beh.no_scale_mask = assemble_u32_le(raw);
                }
            }
        }
    }
    let has_unverified = is_2d || shadows_face_sun || beh.no_scale_mask != 0;
    (RawBehaviour { value: beh }, has_unverified)
}
