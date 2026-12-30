// SPDX-License-Identifier: Apache-2.0
//! Image, material, layer, layer-folder, line-style, style, and watermark readers for classic `CArchive`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_u16_le, assemble_u32_le};

use crate::classic::objects::{RawDib, RawObject, RawSlot, RawTextureBlock};

use super::{Archive, LayerGroupDest, ObjFrame, PreambleNext, SlotTarget, WalkError};

// resource-cap: MAX_STYLE_ITEMS = 4
const MAX_STYLE_ITEMS: u32 = 1000;

// resource-cap: MAX_STYLE_ITEM_VALUES = 4
const MAX_STYLE_ITEM_VALUES: u32 = 16;

impl Archive<'_, '_> {
    pub(super) fn read_dib_body(&mut self) -> Result<RawDib, WalkError> {
        let subtype = self.u32()?;
        let length = self.u32()?;
        let len = self.check_count(length, 1, "CDib image")?;
        self.charge_bytes(len, "classic CDib image")?;
        let raw = self.take(len)?;
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(len).map_err(|_| WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: "CDib image allocation failed".to_owned(),
        })?;
        bytes.extend_from_slice(raw);
        if subtype == 1 && (self.schema_of("CDib") >= 3 || self.major >= 6) {
            self.skip(4)?; // jpeg_quality
        }
        Ok(RawDib { subtype, bytes })
    }

    pub(super) fn is_line_style_tag(&self) -> bool {
        if self.major < 19 || self.view.remaining() < 2 {
            return false;
        }
        let unread = self.view.unread();
        let tag = assemble_u16_le([unread[0], unread[1]]);
        if tag == 0 {
            return false;
        }
        if tag == 0xFFFF {
            if unread.len() >= 6 {
                let nlen = usize::from(assemble_u16_le([unread[4], unread[5]]));
                return 6_usize
                    .checked_add(nlen)
                    .is_some_and(|end| unread.get(6..end) == Some(b"CCustomLineStyle"));
            }
            return false;
        }
        if tag == 0x7FFF {
            if unread.len() >= 6 {
                let big = assemble_u32_le([unread[2], unread[3], unread[4], unread[5]]);
                if (big & 0x8000_0000) != 0 {
                    let cs = big & 0x7FFF_FFFF;
                    return matches!(self.slot(cs), Some(RawSlot::Class { name, .. }) if name == "CCustomLineStyle");
                }
                return matches!(self.slot(big), Some(RawSlot::Obj { name, .. }) if name == "CCustomLineStyle");
            }
            return false;
        }
        if (tag & 0x8000) != 0 {
            let cs = u32::from(tag & 0x7FFF);
            return matches!(self.slot(cs), Some(RawSlot::Class { name, .. }) if name == "CCustomLineStyle");
        }
        matches!(self.slot(u32::from(tag)), Some(RawSlot::Obj { name, .. }) if name == "CCustomLineStyle")
    }

    pub(super) fn maybe_push_layer_line_style(&mut self, slot: u32) -> Result<(), WalkError> {
        if self.major >= 19 {
            if self.peek_u16()? == 0 {
                self.skip(2)?;
            } else if self.is_line_style_tag() {
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CCustomLineStyle"),
                    target: SlotTarget::LayerLineStyle(slot),
                })?;
            }
        }
        Ok(())
    }

    pub(super) fn read_style_value_text(&mut self, ty: u32) -> Result<String, WalkError> {
        match ty {
            1 => Ok(if self.u8()? != 0 { "1" } else { "0" }.to_owned()),
            3 => Ok(self.i16()?.to_string()),
            4 | 5 => Ok(self.u32()?.to_string()),
            6 => Ok(format!("{}", self.f32()?)),
            7 => Ok(format!("{}", self.f64()?)),
            other => self.fail(format!("unknown CSkpStyle value type {other}")),
        }
    }

    pub(super) fn step_looks_frame(&mut self, frame: &ObjFrame) -> Result<(), WalkError> {
        match *frame {
            ObjFrame::LayerAfterTexPreamble { slot } => {
                if self.has_pid() {
                    self.skip_pid()?;
                }
                self.push_frame(ObjFrame::LayerAfterTexDib { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            ObjFrame::LayerAfterTexDib { slot } => {
                self.skip(16)?; // width_inches, height_inches
                if !self.has_utf16_marker() {
                    self.skip(4)?;
                }
                self.cstring()?; // filename
                let colors = self.array::<9>()?;
                self.cstring()?; // extra
                self.skip(4 + 4 + 8 + 1 + 4)?; // mat_type, colorize, trans, use_trans, tail
                let rgba = [colors[5], colors[6], colors[7], colors[8]];
                if let Some(RawObject::Layer { color, .. }) = self.obj_mut(slot) {
                    *color = Some(rgba);
                }
                self.add_skipped(|s| &mut s.layer_textures, 1)?;
                self.maybe_push_layer_line_style(slot)
            }
            ObjFrame::MaterialAfterTexPreamble { slot } => {
                if self.has_pid() {
                    self.skip_pid()?;
                }
                self.push_frame(ObjFrame::MaterialAfterTexDib { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::MaterialTexDib(slot),
                })?;
                Ok(())
            }
            ObjFrame::MaterialAfterTexDib { slot } => {
                let width_inches = self.f64()?;
                let height_inches = self.f64()?;
                if !self.has_utf16_marker() {
                    self.skip(4)?;
                }
                let filename = self.cstring()?;
                let colors = self.array::<9>()?;
                self.cstring()?; // extra
                let mat_type = self.u32()?;
                let colorize = self.u32()?;
                let transparency = self.f64()?;
                let use_transparency = self.u8()? != 0;
                let avg_rgba = [colors[0], colors[1], colors[2], colors[3]];
                let rgba = [colors[5], colors[6], colors[7], colors[8]];
                if let Some(RawObject::Material {
                    color,
                    avg_color,
                    mat_type: mt,
                    colorize: cz,
                    transparency: tr,
                    use_transparency: utr,
                    texture,
                    ..
                }) = self.obj_mut(slot)
                {
                    *color = rgba;
                    *avg_color = Some(avg_rgba);
                    *mt = mat_type;
                    *cz = colorize;
                    *tr = transparency;
                    *utr = use_transparency;
                    if let Some(tb) = texture.as_mut() {
                        tb.width_inches = width_inches;
                        tb.height_inches = height_inches;
                        tb.filename = filename;
                        tb.colorize = colorize;
                    } else {
                        *texture = Some(RawTextureBlock {
                            dib_slot: None,
                            inline_dib: None,
                            width_inches,
                            height_inches,
                            filename,
                            colorize,
                        });
                    }
                }
                Ok(())
            }
            ObjFrame::BgImageTail => {
                if self.major >= 7 {
                    self.skip(16 + 1 + 8)?;
                    let npts = self.u32()?;
                    let len = self.check_count(npts, 24, "CBackgroundImage points")?;
                    let bytes = len.checked_mul(24).ok_or_else(|| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CBackgroundImage point byte size overflow".to_owned(),
                    })?;
                    self.skip(bytes)?;
                    self.skip(if self.major >= 8 { 36 } else { 32 })?;
                }
                Ok(())
            }
            ObjFrame::StyleDibs { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::StyleDibs {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            ObjFrame::LayerGroupBegin { dest } => {
                if self.has_entity_preamble() && self.has_pid() {
                    let pid = self.read_pid()?;
                    if let LayerGroupDest::Slot(s) = dest {
                        if let Some(RawObject::LayerGroup { pid: dst, .. }) = self.obj_mut(s) {
                            *dst = pid;
                        }
                    }
                }
                let name = self.cstring()?;
                if let LayerGroupDest::Slot(s) = dest {
                    if let Some(RawObject::LayerGroup { name: dst, .. }) = self.obj_mut(s) {
                        *dst = name;
                    }
                }
                let sub_cnt = self.u32()?;
                self.check_count(sub_cnt, 2, "CLayerGroup subfolders")?;
                self.push_frame(ObjFrame::LayerGroupAfterSubs { dest })?;
                if sub_cnt > 0 {
                    self.push_frame(ObjFrame::LayerGroupSubs {
                        dest,
                        remaining: sub_cnt,
                    })?;
                }
                Ok(())
            }
            ObjFrame::LayerGroupSubs { dest, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::LayerGroupSubs {
                            dest,
                            remaining: next_remaining,
                        })?;
                    }
                }
                let target = match dest {
                    LayerGroupDest::Slot(s) => SlotTarget::LayerGroupChild(s),
                    LayerGroupDest::Root => SlotTarget::RootLayerGroupChild,
                    LayerGroupDest::Ignore => SlotTarget::Ignore,
                };
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CLayerGroup"),
                    target,
                })?;
                Ok(())
            }
            ObjFrame::LayerGroupAfterSubs { dest } => {
                let layers = self.read_entity_ref_vec("CLayerGroup layers")?;
                // Classic CLayerGroup trailing byte encodes hidden (0 = visible, 1 = hidden).
                let visible = self.u8()? == 0;
                if let LayerGroupDest::Slot(s) = dest {
                    if let Some(RawObject::LayerGroup {
                        layers: dst,
                        visible: vis,
                        ..
                    }) = self.obj_mut(s)
                    {
                        *dst = layers;
                        *vis = visible;
                    }
                }
                Ok(())
            }
            ObjFrame::StyleItems { slot, remaining } => {
                if let Some(RawObject::Style {
                    properties,
                    pending_wm_key,
                    pending_wms,
                    ..
                }) = self.obj_mut(slot)
                {
                    if let Some(key) = pending_wm_key.take() {
                        let list = pending_wms
                            .iter()
                            .map(u32::to_string)
                            .collect::<Vec<_>>()
                            .join(",");
                        pending_wms.clear();
                        properties.insert(key.to_string(), list);
                    }
                }
                if remaining == 0 {
                    return Ok(());
                }
                self.charge_entities(1, "classic style item")?;
                let oid = self.u32()?;
                let nvals = self.u32()?;
                if nvals > MAX_STYLE_ITEM_VALUES {
                    return self.fail(format!(
                        "CSkpStyle nvals {nvals} exceeds limit {MAX_STYLE_ITEM_VALUES} for id {oid}"
                    ));
                }
                let Some(next_remaining) = remaining.checked_sub(1) else {
                    return Ok(());
                };
                self.push_frame(ObjFrame::StyleItems {
                    slot,
                    remaining: next_remaining,
                })?;
                if oid == 5001 {
                    if let Some(RawObject::Style {
                        pending_wm_key,
                        pending_wms,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *pending_wm_key = Some(oid);
                        pending_wms.clear();
                    }
                    if nvals > 0 {
                        self.push_frame(ObjFrame::StyleWatermarks {
                            slot,
                            remaining: nvals,
                        })?;
                    }
                    return Ok(());
                }
                if oid == 1013 {
                    self.add_skipped(|s| &mut s.style_sketchy, 1)?;
                    self.skip(16 + 4 + 1 + 4 + 4)?;
                    let nw = self.u32()?;
                    let wlen = self.check_count(nw, 4, "CSkpStyle sketchy widths")?;
                    let wbytes = wlen.checked_mul(4).ok_or_else(|| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CSkpStyle sketchy widths byte size overflow".to_owned(),
                    })?;
                    self.skip(wbytes)?;
                    let ndibs = self.u32()?;
                    self.check_count(ndibs, 2, "CSkpStyle sketchy CDibs")?;
                    if ndibs > 0 {
                        self.push_frame(ObjFrame::StyleDibs {
                            slot,
                            remaining: ndibs,
                        })?;
                    }
                    return Ok(());
                }
                let count = self.check_count(nvals, 4, "CSkpStyle value types")?;
                self.charge_array_bytes(count, size_of::<u32>(), "classic style value types")?;
                let mut types = Vec::new();
                types
                    .try_reserve_exact(count)
                    .map_err(|_| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CSkpStyle types allocation failed".to_owned(),
                    })?;
                for _ in 0..count {
                    types.push(self.u32()?);
                }
                self.charge_array_bytes(count, size_of::<String>(), "classic style value list")?;
                let mut parts = Vec::new();
                parts
                    .try_reserve_exact(count)
                    .map_err(|_| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CSkpStyle values allocation failed".to_owned(),
                    })?;
                for ty in types {
                    parts.push(self.read_style_value_text(ty)?);
                }
                let joined = parts.join(",");
                self.charge_bytes(joined.len(), "classic style property entry")?;
                if let Some(RawObject::Style { properties, .. }) = self.obj_mut(slot) {
                    properties.insert(oid.to_string(), joined);
                }
                Ok(())
            }
            ObjFrame::StyleWatermarks { slot, remaining } => {
                if remaining > 1 {
                    if let Some(next_remaining) = remaining.checked_sub(1) {
                        self.push_frame(ObjFrame::StyleWatermarks {
                            slot,
                            remaining: next_remaining,
                        })?;
                    }
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CWatermark"),
                    target: SlotTarget::StyleWatermark(slot),
                })?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn after_preamble_looks(
        &mut self,
        slot: u32,
        next: PreambleNext,
    ) -> Result<(), WalkError> {
        match next {
            PreambleNext::Layer => {
                let lname = self.cstring()?;
                let hidden = self.u8()? != 0;
                if self.major >= 4 {
                    self.skip(2)?;
                }
                if self.has_pid() {
                    self.skip_pid()?;
                }
                self.cstring()?; // layer material name
                let has_tex = self.u8()?;
                if has_tex != 0 && self.major >= 6 {
                    if let Some(RawObject::Layer {
                        name, hidden: h, ..
                    }) = self.obj_mut(slot)
                    {
                        *name = lname;
                        *h = hidden;
                    }
                    self.push_frame(ObjFrame::LayerAfterTexPreamble { slot })?;
                    if self.has_entity_preamble() {
                        self.push_frame(ObjFrame::WaitObject {
                            expect: Some("CAttributeContainer"),
                            target: SlotTarget::Ignore,
                        })?;
                    }
                    return Ok(());
                }
                self.skip(1)?; // flag_hi
                if has_tex != 0 {
                    // discarded-value: pre-v6 layer texture CDib bytes are unrepresented in SkpModel
                    let _ = self.read_dib_body()?;
                    self.skip(16)?; // width_inches, height_inches
                    self.cstring()?; // filename
                    let colors = self.array::<9>()?;
                    self.cstring()?; // extra
                    self.skip(4 + 4 + 8 + 1 + 4)?; // mat_type, colorize, trans, use_trans, tail
                    let rgba = [colors[5], colors[6], colors[7], colors[8]];
                    if let Some(RawObject::Layer {
                        name,
                        hidden: h,
                        color,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *name = lname;
                        *h = hidden;
                        *color = Some(rgba);
                    }
                    self.add_skipped(|s| &mut s.layer_textures, 1)?;
                } else {
                    let rgba = self.array::<4>()?;
                    self.cstring()?; // empty texture path
                    self.skip(if self.major < 4 { 17 } else { 21 })?;
                    if let Some(RawObject::Layer {
                        name,
                        hidden: h,
                        color,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *name = lname;
                        *h = hidden;
                        *color = Some(rgba);
                    }
                }
                self.maybe_push_layer_line_style(slot)
            }
            PreambleNext::CustomLineStyle { second_preamble } => {
                if second_preamble {
                    self.push_preamble_then(
                        slot,
                        true,
                        PreambleNext::CustomLineStyle {
                            second_preamble: false,
                        },
                    )
                } else {
                    let ls_name = self.cstring()?;
                    let pattern = self.cstring()?;
                    let vals = self.f64s::<3>()?;
                    if let Some(RawObject::CustomLineStyle {
                        name,
                        pattern: pat,
                        vals: v,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *name = ls_name;
                        *pat = pattern;
                        *v = vals;
                    }
                    Ok(())
                }
            }
            PreambleNext::Material => {
                let mname = self.cstring()?;
                let has_tex = self.u8()?;
                if has_tex != 0 && self.major >= 6 {
                    if let Some(RawObject::Material { name, .. }) = self.obj_mut(slot) {
                        *name = mname;
                    }
                    self.push_frame(ObjFrame::MaterialAfterTexPreamble { slot })?;
                    if self.has_entity_preamble() {
                        self.push_frame(ObjFrame::WaitObject {
                            expect: Some("CAttributeContainer"),
                            target: SlotTarget::Ignore,
                        })?;
                    }
                    return Ok(());
                }
                self.skip(1)?; // flag_hi
                if has_tex != 0 {
                    let dib = self.read_dib_body()?;
                    let width_inches = self.f64()?;
                    let height_inches = self.f64()?;
                    let filename = self.cstring()?;
                    let colors = self.array::<9>()?;
                    self.cstring()?; // extra
                    let mat_type = self.u32()?;
                    let colorize = self.u32()?;
                    let transparency = self.f64()?;
                    let use_transparency = self.u8()? != 0;
                    let avg_rgba = [colors[0], colors[1], colors[2], colors[3]];
                    let rgba = [colors[5], colors[6], colors[7], colors[8]];
                    if let Some(RawObject::Material {
                        name,
                        color,
                        avg_color,
                        mat_type: mt,
                        colorize: cz,
                        transparency: tr,
                        use_transparency: utr,
                        texture,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *name = mname;
                        *color = rgba;
                        *avg_color = Some(avg_rgba);
                        *mt = mat_type;
                        *cz = colorize;
                        *tr = transparency;
                        *utr = use_transparency;
                        *texture = Some(RawTextureBlock {
                            dib_slot: None,
                            inline_dib: Some(dib),
                            width_inches,
                            height_inches,
                            filename,
                            colorize,
                        });
                    }
                } else {
                    let rgba = self.array::<4>()?;
                    self.cstring()?; // empty texture path
                    let mat_type = self.u32()?;
                    let colorize = self.u32()?;
                    let transparency = self.f64()?;
                    let use_transparency = self.u8()? != 0;
                    if let Some(RawObject::Material {
                        name,
                        color,
                        mat_type: mt,
                        colorize: cz,
                        transparency: tr,
                        use_transparency: utr,
                        ..
                    }) = self.obj_mut(slot)
                    {
                        *name = mname;
                        *color = rgba;
                        *mt = mat_type;
                        *cz = colorize;
                        *tr = transparency;
                        *utr = use_transparency;
                    }
                }
                Ok(())
            }
            PreambleNext::BackgroundImage => {
                self.cstring()?; // filename
                if self.major >= 7 {
                    self.skip(4)?;
                    self.push_frame(ObjFrame::BgImageTail)?;
                } else {
                    self.skip(1 + 8)?;
                    let npts = self.u32()?;
                    let len = self.check_count(npts, 24, "CBackgroundImage points")?;
                    let bytes = len.checked_mul(24).ok_or_else(|| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CBackgroundImage point byte size overflow".to_owned(),
                    })?;
                    self.skip(bytes)?;
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            PreambleNext::LayerGroup => {
                let name = self.cstring()?;
                if let Some(RawObject::LayerGroup { name: dst, .. }) = self.obj_mut(slot) {
                    *dst = name;
                }
                let sub_cnt = self.u32()?;
                self.check_count(sub_cnt, 2, "CLayerGroup subfolders")?;
                self.push_frame(ObjFrame::LayerGroupAfterSubs {
                    dest: LayerGroupDest::Slot(slot),
                })?;
                if sub_cnt > 0 {
                    self.push_frame(ObjFrame::LayerGroupSubs {
                        dest: LayerGroupDest::Slot(slot),
                        remaining: sub_cnt,
                    })?;
                }
                Ok(())
            }
            PreambleNext::Style => {
                let guid = self.array::<16>()?;
                let src_path = self.cstring()?;
                self.skip(4)?; // style version
                let sname = self.cstring()?;
                let desc = self.cstring()?;
                let count = self.u32()?;
                if count > MAX_STYLE_ITEMS {
                    return self.fail(format!(
                        "CSkpStyle option count {count} exceeds limit {MAX_STYLE_ITEMS}"
                    ));
                }
                self.check_count(count, 8, "CSkpStyle options")?;
                if let Some(RawObject::Style {
                    guid: g,
                    src_path: sp,
                    name,
                    description,
                    ..
                }) = self.obj_mut(slot)
                {
                    *g = guid;
                    *sp = src_path;
                    *name = sname;
                    *description = desc;
                }
                self.push_frame(ObjFrame::StyleItems {
                    slot,
                    remaining: count,
                })
            }
            PreambleNext::Watermark => {
                self.skip(1)?; // info_found
                self.cstring()?; // info_filename
                self.skip(29)?;
                self.cstring()?; // watermark name
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
