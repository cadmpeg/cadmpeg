// SPDX-License-Identifier: Apache-2.0
//! Explicit-stack MFC `CArchive` reader for classic `SketchUp` files.
//!
//! Uses a heap frame stack instead of Rust recursion so deeply nested
//! component trees and attribute arrays cannot overflow the thread stack,
//! while charging memory and entities before every allocation.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attrs;
mod dispatch;
mod geometry;
mod looks;
mod scene;

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::bytes::{assemble_f64_le, assemble_u16_le, assemble_u32_le, assemble_u64_le};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::objects::{RawInstanceKind, RawObject, RawSlot, SkippedCounts};

// resource-cap: MAX_CLASS_NAME_BYTES = 2
const MAX_CLASS_NAME_BYTES: usize = 128;

// resource-cap: MAX_SINGLE_STRING_BYTES = 2
const MAX_SINGLE_STRING_BYTES: usize = 64 * 1024 * 1024;

// resource-cap: MAX_ATTR_ARRAY_DEPTH = 4
const MAX_ATTR_ARRAY_DEPTH: usize = 256;

/// Error returned when classic stream decoding halts.
#[derive(Debug)]
pub(super) enum WalkError {
    /// Non-fatal stream format error; previously decoded slots remain intact.
    Stop {
        offset: usize,
        context: String,
        reason: String,
    },
    /// Fatal policy/session limit refusal propagated straight to the caller.
    Fatal(CodecError),
}

impl From<CodecError> for WalkError {
    fn from(error: CodecError) -> Self {
        Self::Fatal(error)
    }
}

pub(super) enum TagOutcome {
    Null,
    BackRef(u32),
    NewObject { name: String },
}

#[derive(Clone, Copy)]
pub(super) enum SlotTarget {
    Ignore,
    AttrContainerChild(u32),
    PreambleAttrs(u32),
    DrawLayer(u32),
    EdgeV1(u32),
    EdgeV2(u32),
    EdgeCurve(u32),
    EdgeUseEdge(u32),
    LoopUse(u32),
    FaceLoop(u32),
    LayerLineStyle(u32),
    MaterialTexDib(u32),
    DefLayer(u32),
    DefActiveLayer(u32),
    DefEntity(u32),
    InstDef(u32),
    DimFont(u32),
    TextFont(u32),
    ConnTarget(u32, ConnSlot),
    ConnPath1(u32, ConnSlot),
    ConnPath2(u32, ConnSlot),
    StyleWatermark(u32),
    PageCamera(u32),
    PageStyle(u32),
    LayerGroupChild(u32),
    RootLayerGroupChild,
    DimRadFont(u32),
}

#[derive(Clone, Copy)]
pub(super) enum ConnSlot {
    Dim1,
    Dim2,
    Text,
}

#[derive(Clone, Copy)]
pub(super) enum PreambleNext {
    AttrContainer,
    AttrNamed,
    FaceTextureCoords,
    Layer,
    CustomLineStyle { second_preamble: bool },
    Material,
    Vertex,
    Edge,
    Curve,
    ArcCurve,
    EdgeUse,
    Loop,
    Face,
    Thumbnail,
    ComponentDefinition,
    Instance(RawInstanceKind),
    Relationship,
    ConstructionLine,
    ConstructionPoint,
    SectionPlane,
    SkFont,
    DimensionLinear,
    DimensionRadial,
    Polyline3d,
    BackgroundImage,
    LayerGroup,
    Text,
    Style,
    ViewPage,
    Watermark,
}

#[derive(Clone, Copy)]
pub(super) enum LayerGroupDest {
    Ignore,
    Slot(u32),
    Root,
}

pub(super) enum ObjFrame {
    WaitObject {
        expect: Option<&'static str>,
        target: SlotTarget,
    },
    AfterPreamble {
        slot: u32,
        next: PreambleNext,
    },
    AttrContainerChildren {
        slot: u32,
    },
    LayerAfterTexPreamble {
        slot: u32,
    },
    LayerAfterTexDib {
        slot: u32,
    },
    MaterialAfterTexPreamble {
        slot: u32,
    },
    MaterialAfterTexDib {
        slot: u32,
    },
    CurveBody {
        slot: u32,
    },
    ArcCurveBody {
        slot: u32,
    },
    EdgeAfterDraw {
        slot: u32,
    },
    LoopUses {
        slot: u32,
    },
    FaceAfterDraw {
        slot: u32,
    },
    FaceLoops {
        slot: u32,
        remaining: u32,
    },
    FaceTail {
        slot: u32,
    },
    DefAfterLayers {
        slot: u32,
    },
    DefLayers {
        slot: u32,
        remaining: u32,
    },
    DefAfterActiveLayer {
        slot: u32,
    },
    DefAfterRootLayerGroup {
        slot: u32,
    },
    DefEntities {
        slot: u32,
        remaining: u32,
    },
    DefAfterEntities {
        slot: u32,
    },
    DefRels {
        slot: u32,
        remaining: u32,
    },
    DefAfterRels {
        slot: u32,
    },
    EdgeUseAfterEdge {
        slot: u32,
    },
    InstAfterDraw {
        slot: u32,
        kind: RawInstanceKind,
    },
    InstTail {
        slot: u32,
    },
    ConstructionLineAfterDraw {
        slot: u32,
    },
    ConstructionPointAfterDraw {
        slot: u32,
    },
    SectionPlaneAfterDraw {
        slot: u32,
    },
    Polyline3dAfterDraw,
    DimAfterDraw {
        slot: u32,
    },
    DimAfterFont {
        slot: u32,
    },
    DimConn1 {
        slot: u32,
    },
    DimConn2 {
        slot: u32,
    },
    DimTail {
        slot: u32,
    },
    DimRadAfterDraw {
        slot: u32,
    },
    DimRadTail {
        slot: u32,
    },
    BgImageTail,
    StyleDibs {
        slot: u32,
        remaining: u32,
    },
    PageAfterBgImage {
        read_png_flags: bool,
    },
    LayerGroupBegin {
        dest: LayerGroupDest,
    },
    LayerGroupAfterSubs {
        dest: LayerGroupDest,
    },
    LayerGroupSubs {
        dest: LayerGroupDest,
        remaining: u32,
    },
    TextAfterDraw {
        slot: u32,
    },
    TextAfterFont {
        slot: u32,
    },
    TextTail {
        slot: u32,
    },
    ConnPathLoop {
        slot: u32,
        which: ConnSlot,
        is_second: bool,
        remaining: u32,
    },
    ConnAfterTarget {
        slot: u32,
        which: ConnSlot,
    },
    StyleItems {
        slot: u32,
        remaining: u32,
    },
    StyleWatermarks {
        slot: u32,
        remaining: u32,
    },
    PageAfterFlags {
        slot: u32,
        flags: u32,
    },
    PageAfterRo {
        slot: u32,
        flags: u32,
    },
    PageAfterStyle {
        slot: u32,
        flags: u32,
    },
    PageAfterShadow {
        slot: u32,
        flags: u32,
    },
    PageAfterAxes {
        slot: u32,
        flags: u32,
    },
    CloseObject {
        depth_cost: bool,
    },
}

/// Stateful classic `CArchive` stream reader with shared 1-based slot map.
pub(super) struct Archive<'ctx, 'a> {
    pub(super) ctx: &'ctx DecodeContext<'a>,
    pub(super) view: View<'a>,
    pub(super) major: u32,
    pub(super) version_map: BTreeMap<String, u32>,
    pub(super) slots: Vec<RawSlot>,
    pub(super) root_layer_folder_slots: Vec<u32>,
    pub(super) skipped: SkippedCounts,
    pub(super) class_slots: HashMap<String, u32>,
    pub(super) context_label: String,
    pub(super) obj_depth: usize,
    pub(super) max_depth: usize,
    pub(super) stack: Vec<ObjFrame>,
    pub(super) stack_charged_len: usize,
}

impl<'ctx, 'a> Archive<'ctx, 'a> {
    pub(super) fn new(ctx: &'ctx DecodeContext<'a>, view: View<'a>, major: u32) -> Self {
        let max_depth = usize::try_from(ctx.policy().limits.max_recursion_depth).unwrap_or(256);
        Self {
            ctx,
            view,
            major,
            version_map: BTreeMap::new(),
            slots: Vec::new(),
            root_layer_folder_slots: Vec::new(),
            skipped: SkippedCounts::default(),
            class_slots: HashMap::new(),
            context_label: "CSketchUpModel".to_owned(),
            obj_depth: 0,
            max_depth,
            stack: Vec::new(),
            stack_charged_len: 0,
        }
    }

    pub(super) fn fail<T>(&self, reason: impl Into<String>) -> Result<T, WalkError> {
        Err(WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: reason.into(),
        })
    }

    pub(super) fn add_skipped(
        &mut self,
        field: impl FnOnce(&mut SkippedCounts) -> &mut u64,
        delta: u64,
    ) -> Result<(), WalkError> {
        let target = field(&mut self.skipped);
        let Some(next) = target.checked_add(delta) else {
            return self.fail("classic skipped record counter overflows");
        };
        *target = next;
        Ok(())
    }

    pub(super) fn schema_of(&self, class_name: &str) -> u32 {
        self.version_map.get(class_name).copied().unwrap_or(0)
    }

    pub(super) fn has_entity_preamble(&self) -> bool {
        self.major >= 4
    }

    pub(super) fn has_pid(&self) -> bool {
        self.schema_of("CEntity") >= 5 || self.major >= 17
    }

    pub(super) fn charge_entities(
        &self,
        count: u64,
        operation: &'static str,
    ) -> Result<(), WalkError> {
        if count > 0 {
            self.ctx.charge_entities(count, operation)?;
        }
        Ok(())
    }

    pub(super) fn charge_bytes(
        &self,
        bytes: usize,
        operation: &'static str,
    ) -> Result<(), WalkError> {
        if bytes > 0 {
            self.ctx.retain_bytes(u64_from_index(bytes), operation)?;
        }
        Ok(())
    }

    fn charge_array_bytes(
        &self,
        count: usize,
        elem_size: usize,
        operation: &'static str,
    ) -> Result<(), WalkError> {
        let bytes = count
            .checked_mul(elem_size)
            .ok_or_else(|| WalkError::Stop {
                offset: self.view.position(),
                context: self.context_label.clone(),
                reason: format!("{operation} byte size overflows"),
            })?;
        self.charge_bytes(bytes, operation)
    }

    fn push_frame(&mut self, frame: ObjFrame) -> Result<(), WalkError> {
        let next_len = self
            .stack
            .len()
            .checked_add(1)
            .ok_or_else(|| WalkError::Stop {
                offset: self.view.position(),
                context: self.context_label.clone(),
                reason: "classic frame stack depth overflows".to_owned(),
            })?;
        if next_len > self.stack_charged_len {
            self.charge_bytes(size_of::<ObjFrame>(), "classic frame stack")?;
            self.stack_charged_len = next_len;
        }
        self.stack.push(frame);
        Ok(())
    }

    pub(super) fn check_count(
        &self,
        count: u32,
        min_elem_bytes: usize,
        what: &str,
    ) -> Result<usize, WalkError> {
        self.view
            .counted(u64::from(count), min_elem_bytes)
            .map(cadmpeg_core::decode::BoundedCount::get)
            .ok_or_else(|| WalkError::Stop {
                offset: self.view.position(),
                context: self.context_label.clone(),
                reason: format!("{what} count {count} exceeds remaining stream bytes"),
            })
    }

    pub(super) fn u8(&mut self) -> Result<u8, WalkError> {
        self.view.u8().ok_or_else(|| self.truncated("u8"))
    }

    pub(super) fn u16(&mut self) -> Result<u16, WalkError> {
        self.view.u16_le().ok_or_else(|| self.truncated("u16"))
    }

    pub(super) fn i16(&mut self) -> Result<i16, WalkError> {
        self.view.i16_le().ok_or_else(|| self.truncated("i16"))
    }

    pub(super) fn u32(&mut self) -> Result<u32, WalkError> {
        self.view.u32_le().ok_or_else(|| self.truncated("u32"))
    }

    pub(super) fn i32(&mut self) -> Result<i32, WalkError> {
        self.view.i32_le().ok_or_else(|| self.truncated("i32"))
    }

    pub(super) fn f32(&mut self) -> Result<f32, WalkError> {
        self.view.f32_le().ok_or_else(|| self.truncated("f32"))
    }

    pub(super) fn f64(&mut self) -> Result<f64, WalkError> {
        self.view.f64_le().ok_or_else(|| self.truncated("f64"))
    }

    pub(super) fn vec3(&mut self) -> Result<[f64; 3], WalkError> {
        Ok([self.f64()?, self.f64()?, self.f64()?])
    }

    pub(super) fn f64s<const N: usize>(&mut self) -> Result<[f64; N], WalkError> {
        let mut out = [0.0; N];
        for slot in &mut out {
            *slot = self.f64()?;
        }
        Ok(out)
    }

    pub(super) fn array<const N: usize>(&mut self) -> Result<[u8; N], WalkError> {
        self.view
            .array::<N>()
            .ok_or_else(|| self.truncated("fixed byte array"))
    }

    pub(super) fn take(&mut self, len: usize) -> Result<&'a [u8], WalkError> {
        self.view
            .take(len)
            .ok_or_else(|| self.truncated("byte slice"))
    }

    pub(super) fn skip(&mut self, len: usize) -> Result<(), WalkError> {
        self.view
            .skip(len)
            .ok_or_else(|| self.truncated("skipped bytes"))
    }

    fn peek_u16(&self) -> Result<u16, WalkError> {
        let mut tmp = self.view;
        tmp.u16_le().ok_or_else(|| self.truncated("peek u16"))
    }

    fn has_utf16_marker(&self) -> bool {
        self.view.unread().starts_with(&[0xFF, 0xFE, 0xFF])
    }

    fn truncated(&self, what: &str) -> WalkError {
        WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: format!("truncated while reading {what}"),
        }
    }

    pub(super) fn cstring(&mut self) -> Result<String, WalkError> {
        let marker = self.array::<3>()?;
        if marker != [0xFF, 0xFE, 0xFF] {
            return self.fail("expected UTF-16LE CString marker");
        }
        let count = self.read_cstring_len()?;
        let byte_len = count.checked_mul(2).ok_or_else(|| WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: "UTF-16LE string byte length overflows".to_owned(),
        })?;
        if byte_len > MAX_SINGLE_STRING_BYTES || self.view.remaining() < byte_len {
            return self.fail(format!("UTF-16LE string length {count} exceeds stream"));
        }
        // Charge worst-case UTF-8 expansion (3 bytes per UTF-16 code unit) before allocating.
        let utf8_upper = count.checked_mul(3).ok_or_else(|| WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: "UTF-16LE string retained byte bound overflows".to_owned(),
        })?;
        self.charge_bytes(utf8_upper, "classic UTF-16LE string")?;
        let raw = self.take(byte_len)?;
        let mut text = String::new();
        text.try_reserve(count).map_err(|_| WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: "UTF-16LE string allocation failed".to_owned(),
        })?;
        for ch in char::decode_utf16(
            raw.chunks_exact(2)
                .map(|chunk| assemble_u16_le([chunk[0], chunk[1]])),
        ) {
            text.push(ch.unwrap_or(char::REPLACEMENT_CHARACTER));
        }
        Ok(text)
    }

    fn read_cstring_len(&mut self) -> Result<usize, WalkError> {
        let len_u8 = self.u8()?;
        if len_u8 < 0xFF {
            return Ok(usize::from(len_u8));
        }
        let len_u16 = self.u16()?;
        if len_u16 < 0xFFFF {
            return Ok(usize::from(len_u16));
        }
        let len_u32 = self.u32()?;
        Ok(index_from_u32(len_u32))
    }

    pub(super) fn alloc_slot(&mut self, slot: RawSlot) -> Result<u32, WalkError> {
        let next = self
            .slots
            .len()
            .checked_add(1)
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| WalkError::Stop {
                offset: self.view.position(),
                context: self.context_label.clone(),
                reason: "MFC store-map slot index overflows u32".to_owned(),
            })?;
        let slot_bytes = match &slot {
            RawSlot::Class { .. } => size_of::<RawSlot>(),
            RawSlot::Obj { .. } => size_of::<RawSlot>()
                .checked_add(size_of::<RawObject>())
                .ok_or_else(|| WalkError::Stop {
                    offset: self.view.position(),
                    context: self.context_label.clone(),
                    reason: "slot byte accounting overflows".to_owned(),
                })?,
        };
        self.charge_bytes(slot_bytes, "classic MFC slot")?;
        self.charge_entities(1, "classic MFC object")?;
        self.slots.push(slot);
        Ok(next)
    }

    pub(super) fn slot(&self, id: u32) -> Option<&RawSlot> {
        id.checked_sub(1)
            .map(index_from_u32)
            .and_then(|idx| self.slots.get(idx))
    }

    fn slot_mut(&mut self, id: u32) -> Option<&mut RawSlot> {
        id.checked_sub(1)
            .map(index_from_u32)
            .and_then(|idx| self.slots.get_mut(idx))
    }

    fn obj_mut(&mut self, id: u32) -> Option<&mut RawObject> {
        match self.slot_mut(id) {
            Some(RawSlot::Obj { data, .. }) => Some(data.as_mut()),
            _ => None,
        }
    }

    pub(super) fn read_tag(&mut self) -> Result<TagOutcome, WalkError> {
        let tag = self.u16()?;
        if tag == 0 {
            return Ok(TagOutcome::Null);
        }
        if tag == 0xFFFF {
            self.skip(2)?; // class schema
            let name_len = usize::from(self.u16()?);
            if name_len == 0 || name_len > MAX_CLASS_NAME_BYTES {
                return self.fail(format!("implausible MFC class name length {name_len}"));
            }
            let raw_name = self.take(name_len)?;
            if !raw_name.iter().all(|b| (32..127).contains(b)) {
                return self.fail("non-ASCII MFC class name");
            }
            self.charge_bytes(raw_name.len(), "classic MFC class name")?;
            let name = String::from_utf8_lossy(raw_name).into_owned();
            let class_slot = self.alloc_slot(RawSlot::Class { name: name.clone() })?;
            self.class_slots.insert(name.clone(), class_slot);
            return Ok(TagOutcome::NewObject { name });
        }
        if tag == 0x7FFF {
            let big = self.u32()?;
            if (big & 0x8000_0000) != 0 {
                let class_slot = big & 0x7FFF_FFFF;
                let Some(RawSlot::Class { name, .. }) = self.slot(class_slot) else {
                    return self.fail(format!("big class-ref to unknown class slot {class_slot}"));
                };
                return Ok(TagOutcome::NewObject { name: name.clone() });
            }
            return Ok(TagOutcome::BackRef(big));
        }
        if (tag & 0x8000) != 0 {
            let class_slot = u32::from(tag & 0x7FFF);
            let Some(RawSlot::Class { name, .. }) = self.slot(class_slot) else {
                return self.fail(format!("class-ref to unknown class slot {class_slot}"));
            };
            return Ok(TagOutcome::NewObject { name: name.clone() });
        }
        Ok(TagOutcome::BackRef(u32::from(tag)))
    }

    fn read_pid(&mut self) -> Result<u64, WalkError> {
        let mask = self.u8()?;
        let mut bytes = [0_u8; 8];
        for (bit, slot) in (0_u32..8).zip(&mut bytes) {
            if let Some(flag) = 1_u8.checked_shl(bit) {
                if (mask & flag) != 0 {
                    *slot = self.u8()?;
                }
            }
        }
        Ok(assemble_u64_le(bytes))
    }

    fn skip_pid(&mut self) -> Result<(), WalkError> {
        let mask = self.u8()?;
        self.skip(usize::try_from(mask.count_ones()).unwrap_or(8))
    }

    pub(super) fn read_root_layer_group(&mut self) -> Result<(), WalkError> {
        let base_len = self.stack.len();
        self.push_frame(ObjFrame::LayerGroupBegin {
            dest: LayerGroupDest::Root,
        })?;
        if self.has_entity_preamble() {
            self.push_frame(ObjFrame::WaitObject {
                expect: Some("CAttributeContainer"),
                target: SlotTarget::Ignore,
            })?;
        }
        self.drive_stack(base_len)
    }

    pub(super) fn skip_inline_preamble(&mut self) -> Result<(), WalkError> {
        if !self.has_entity_preamble() {
            return Ok(());
        }
        // discarded-value: preamble attribute container is registered in the store map and not attached to this section
        let _ = self.read_object(Some("CAttributeContainer"))?;
        if self.has_pid() {
            self.skip_pid()?;
        }
        Ok(())
    }

    /// Reads an MFC object starting at the current cursor position using the
    /// explicit heap frame stack (top-level section entry point only).
    pub(super) fn read_object(
        &mut self,
        expect: Option<&'static str>,
    ) -> Result<Option<u32>, WalkError> {
        let base_len = self.stack.len();
        let started = self.begin_object_tag(expect, None)?;
        if started.is_none() {
            return Ok(None);
        }
        self.drive_stack(base_len)?;
        Ok(started)
    }

    pub(super) fn skip_inline_draw_base(&mut self) -> Result<(), WalkError> {
        let (_, inline_layer) = self.read_draw_base_head()?;
        if inline_layer {
            // discarded-value: root CComponent layer reference is registered in the store map
            let _ = self.read_object(Some("CLayer"))?;
        }
        Ok(())
    }

    fn validate_obj_back_ref(
        &self,
        slot_id: u32,
        expect: Option<&'static str>,
    ) -> Result<(), WalkError> {
        let Some(slot) = self.slot(slot_id) else {
            return match self.slots.len().checked_add(1) {
                Some(next) => {
                    self.fail(format!("back-ref to unknown slot {slot_id} (next={next})"))
                }
                None => self.fail(format!(
                    "back-ref to unknown slot {slot_id} (slot_count={})",
                    self.slots.len()
                )),
            };
        };
        match slot {
            RawSlot::Class { name, .. } => {
                self.fail(format!("back-ref to class slot {slot_id} ({name})"))
            }
            RawSlot::Obj { name, .. } => {
                if let Some(expected) = expect {
                    if name != expected {
                        return self.fail(format!(
                            "expected {expected} back-ref, got slot {slot_id} ({name})"
                        ));
                    }
                }
                Ok(())
            }
        }
    }

    pub(super) fn read_entity_ref_non_inline(&mut self) -> Result<Option<u32>, WalkError> {
        let tag = self.u16()?;
        if tag == 0 {
            return Ok(None);
        }
        if tag == 0x7FFF {
            let big = self.u32()?;
            if (big & 0x8000_0000) != 0 {
                return self.fail("entity ref unexpectedly declares a class");
            }
            self.validate_obj_back_ref(big, None)?;
            return Ok(Some(big));
        }
        if tag == 0xFFFF || (tag & 0x8000) != 0 {
            return self.fail(format!("entity ref unexpectedly uses tag 0x{tag:04x}"));
        }
        let id = u32::from(tag);
        self.validate_obj_back_ref(id, None)?;
        Ok(Some(id))
    }

    fn read_entity_ref_maybe_inline(
        &mut self,
        target: SlotTarget,
    ) -> Result<Option<u32>, WalkError> {
        let tag = self.peek_u16()?;
        if tag == 0 {
            self.skip(2)?;
            self.assign_slot(target, None)?;
            return Ok(None);
        }
        if tag == 0x7FFF {
            let unread = self.view.unread();
            if unread.len() < 6 {
                return Err(self.truncated("big entity ref"));
            }
            let big = assemble_u32_le([unread[2], unread[3], unread[4], unread[5]]);
            if (big & 0x8000_0000) != 0 {
                return self.begin_object_tag(None, Some(target));
            }
            self.skip(6)?;
            self.validate_obj_back_ref(big, None)?;
            self.assign_slot(target, Some(big))?;
            return Ok(Some(big));
        }
        if tag == 0xFFFF || (tag & 0x8000) != 0 {
            return self.begin_object_tag(None, Some(target));
        }
        let id = u32::from(self.u16()?);
        self.validate_obj_back_ref(id, None)?;
        self.assign_slot(target, Some(id))?;
        Ok(Some(id))
    }

    fn begin_object_tag(
        &mut self,
        expect: Option<&'static str>,
        assign_target: Option<SlotTarget>,
    ) -> Result<Option<u32>, WalkError> {
        let outcome = self.read_tag()?;
        match outcome {
            TagOutcome::Null => {
                if let Some(target) = assign_target {
                    self.assign_slot(target, None)?;
                }
                Ok(None)
            }
            TagOutcome::BackRef(slot_id) => {
                self.validate_obj_back_ref(slot_id, expect)?;
                if let Some(target) = assign_target {
                    self.assign_slot(target, Some(slot_id))?;
                }
                Ok(Some(slot_id))
            }
            TagOutcome::NewObject { name, .. } => {
                if let Some(expected) = expect {
                    if name != expected {
                        return self.fail(format!("expected {expected}, got {name}"));
                    }
                }
                if self.obj_depth >= self.max_depth {
                    return self.fail(format!(
                        "classic object nesting exceeded depth limit {}",
                        self.max_depth
                    ));
                }
                let obj_slot = self.alloc_slot(RawSlot::Obj {
                    name: name.clone(),
                    pid: 0,
                    data: Box::new(RawObject::Pending),
                })?;
                if let Some(target) = assign_target {
                    self.assign_slot(target, Some(obj_slot))?;
                }
                self.context_label = format!("{name}#{obj_slot}");
                self.obj_depth = self
                    .obj_depth
                    .checked_add(1)
                    .ok_or_else(|| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "object depth overflows".to_owned(),
                    })?;
                self.push_frame(ObjFrame::CloseObject { depth_cost: true })?;
                self.push_object_start(&name, obj_slot)?;
                Ok(Some(obj_slot))
            }
        }
    }

    fn push_preamble_then(
        &mut self,
        slot: u32,
        early: bool,
        next: PreambleNext,
    ) -> Result<(), WalkError> {
        self.push_frame(ObjFrame::AfterPreamble { slot, next })?;
        if !early || self.has_entity_preamble() {
            self.push_frame(ObjFrame::WaitObject {
                expect: Some("CAttributeContainer"),
                target: SlotTarget::PreambleAttrs(slot),
            })?;
        }
        Ok(())
    }

    fn replace_obj(&mut self, slot: u32, obj: RawObject) {
        if let Some(RawSlot::Obj { data, .. }) = self.slot_mut(slot) {
            **data = obj;
        }
    }

    fn drive_stack(&mut self, base_len: usize) -> Result<(), WalkError> {
        while self.stack.len() > base_len {
            let Some(frame) = self.stack.pop() else {
                break;
            };
            self.step_frame(&frame)?;
        }
        Ok(())
    }

    fn step_frame(&mut self, frame: &ObjFrame) -> Result<(), WalkError> {
        match *frame {
            ObjFrame::CloseObject { depth_cost } => {
                if depth_cost {
                    if let Some(next) = self.obj_depth.checked_sub(1) {
                        self.obj_depth = next;
                    }
                }
                Ok(())
            }
            ObjFrame::WaitObject { expect, target } => {
                // discarded-value: begin_object_tag assigns the slot to `target` directly
                let _ = self.begin_object_tag(expect, Some(target))?;
                Ok(())
            }
            ObjFrame::AfterPreamble { slot, next } => self.after_preamble(slot, next),
            ObjFrame::AttrContainerChildren { .. } => self.step_attr_frame(frame),
            ObjFrame::LayerAfterTexPreamble { .. }
            | ObjFrame::LayerAfterTexDib { .. }
            | ObjFrame::MaterialAfterTexPreamble { .. }
            | ObjFrame::MaterialAfterTexDib { .. }
            | ObjFrame::BgImageTail
            | ObjFrame::StyleDibs { .. }
            | ObjFrame::LayerGroupBegin { .. }
            | ObjFrame::LayerGroupSubs { .. }
            | ObjFrame::LayerGroupAfterSubs { .. }
            | ObjFrame::StyleItems { .. }
            | ObjFrame::StyleWatermarks { .. } => self.step_looks_frame(frame),
            ObjFrame::CurveBody { .. }
            | ObjFrame::ArcCurveBody { .. }
            | ObjFrame::EdgeAfterDraw { .. }
            | ObjFrame::EdgeUseAfterEdge { .. }
            | ObjFrame::LoopUses { .. }
            | ObjFrame::FaceAfterDraw { .. }
            | ObjFrame::FaceLoops { .. }
            | ObjFrame::FaceTail { .. }
            | ObjFrame::DefAfterLayers { .. }
            | ObjFrame::DefLayers { .. }
            | ObjFrame::DefAfterActiveLayer { .. }
            | ObjFrame::DefAfterRootLayerGroup { .. }
            | ObjFrame::DefEntities { .. }
            | ObjFrame::DefAfterEntities { .. }
            | ObjFrame::DefRels { .. }
            | ObjFrame::DefAfterRels { .. }
            | ObjFrame::InstAfterDraw { .. }
            | ObjFrame::InstTail { .. }
            | ObjFrame::ConstructionLineAfterDraw { .. }
            | ObjFrame::ConstructionPointAfterDraw { .. }
            | ObjFrame::SectionPlaneAfterDraw { .. }
            | ObjFrame::Polyline3dAfterDraw => self.step_geometry_frame(frame),
            ObjFrame::DimAfterDraw { .. }
            | ObjFrame::DimAfterFont { .. }
            | ObjFrame::DimConn1 { .. }
            | ObjFrame::DimConn2 { .. }
            | ObjFrame::DimTail { .. }
            | ObjFrame::DimRadAfterDraw { .. }
            | ObjFrame::DimRadTail { .. }
            | ObjFrame::PageAfterBgImage { .. }
            | ObjFrame::TextAfterDraw { .. }
            | ObjFrame::TextAfterFont { .. }
            | ObjFrame::TextTail { .. }
            | ObjFrame::ConnAfterTarget { .. }
            | ObjFrame::ConnPathLoop { .. }
            | ObjFrame::PageAfterFlags { .. }
            | ObjFrame::PageAfterRo { .. }
            | ObjFrame::PageAfterStyle { .. }
            | ObjFrame::PageAfterShadow { .. }
            | ObjFrame::PageAfterAxes { .. } => self.step_scene_frame(frame),
        }
    }

    fn after_preamble(&mut self, slot: u32, next: PreambleNext) -> Result<(), WalkError> {
        let pid = if self.has_entity_preamble() && self.has_pid() {
            self.read_pid()?
        } else {
            0
        };
        if pid != 0 {
            if let Some(RawSlot::Obj { pid: slot_pid, .. }) = self.slot_mut(slot) {
                *slot_pid = pid;
            }
            self.set_obj_pid(slot, pid);
        }

        match next {
            PreambleNext::AttrContainer
            | PreambleNext::AttrNamed
            | PreambleNext::FaceTextureCoords => self.after_preamble_attr(slot, next),
            PreambleNext::Layer
            | PreambleNext::CustomLineStyle { .. }
            | PreambleNext::Material
            | PreambleNext::BackgroundImage
            | PreambleNext::LayerGroup
            | PreambleNext::Style
            | PreambleNext::Watermark => self.after_preamble_looks(slot, next),
            PreambleNext::Vertex
            | PreambleNext::Edge
            | PreambleNext::Curve
            | PreambleNext::ArcCurve
            | PreambleNext::EdgeUse
            | PreambleNext::Loop
            | PreambleNext::Face
            | PreambleNext::Thumbnail
            | PreambleNext::ComponentDefinition
            | PreambleNext::Instance(_)
            | PreambleNext::Relationship
            | PreambleNext::ConstructionLine
            | PreambleNext::ConstructionPoint
            | PreambleNext::SectionPlane
            | PreambleNext::Polyline3d => self.after_preamble_geometry(slot, next),
            PreambleNext::SkFont
            | PreambleNext::DimensionLinear
            | PreambleNext::DimensionRadial
            | PreambleNext::Text
            | PreambleNext::ViewPage => self.after_preamble_scene(slot, next),
        }
    }

    fn read_entity_ref_vec(&mut self, what: &str) -> Result<Vec<u32>, WalkError> {
        let count = self.u32()?;
        let len = self.check_count(count, 2, what)?;
        self.charge_array_bytes(len, size_of::<u32>(), "classic entity ref list")?;
        let mut out = Vec::new();
        out.try_reserve_exact(len).map_err(|_| WalkError::Stop {
            offset: self.view.position(),
            context: self.context_label.clone(),
            reason: format!("{what} allocation failed"),
        })?;
        for _ in 0..len {
            if let Some(id) = self.read_entity_ref_non_inline()? {
                out.push(id);
            }
        }
        Ok(out)
    }
}

pub(super) fn read_u32_at(slice: &[u8], offset: usize) -> Result<u32, WalkError> {
    let end = offset.checked_add(4).ok_or_else(|| WalkError::Stop {
        offset,
        context: "slice read".to_owned(),
        reason: "u32 offset overflow".to_owned(),
    })?;
    let bytes: [u8; 4] = slice
        .get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| WalkError::Stop {
            offset,
            context: "slice read".to_owned(),
            reason: "truncated u32".to_owned(),
        })?;
    Ok(assemble_u32_le(bytes))
}

pub(super) fn read_f64_at(slice: &[u8], offset: usize) -> Result<f64, WalkError> {
    let end = offset.checked_add(8).ok_or_else(|| WalkError::Stop {
        offset,
        context: "slice read".to_owned(),
        reason: "f64 offset overflow".to_owned(),
    })?;
    let bytes: [u8; 8] = slice
        .get(offset..end)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| WalkError::Stop {
            offset,
            context: "slice read".to_owned(),
            reason: "truncated f64".to_owned(),
        })?;
    Ok(assemble_f64_le(bytes))
}

pub(super) fn read_vec3_at(slice: &[u8], offset: usize) -> Result<[f64; 3], WalkError> {
    let y_off = offset.checked_add(8).ok_or_else(|| WalkError::Stop {
        offset,
        context: "slice read".to_owned(),
        reason: "vec3 offset overflow".to_owned(),
    })?;
    let z_off = offset.checked_add(16).ok_or_else(|| WalkError::Stop {
        offset,
        context: "slice read".to_owned(),
        reason: "vec3 offset overflow".to_owned(),
    })?;
    Ok([
        read_f64_at(slice, offset)?,
        read_f64_at(slice, y_off)?,
        read_f64_at(slice, z_off)?,
    ])
}

pub(super) fn read_f64_opt(slice: &[u8], offset: usize) -> Option<f64> {
    let val = read_f64_at(slice, offset).ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::Archive;

    #[test]
    fn read_pid_handles_empty_sparse_and_full_masks() {
        let bytes = [
            0x00, 0x81, 0x11, 0x88, 0xFF, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08,
        ];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut ar = Archive::new(&ctx, view, 17);
        assert_eq!(ar.read_pid().unwrap(), 0);
        assert_eq!(ar.read_pid().unwrap(), 0x8800_0000_0000_0011);
        assert_eq!(ar.read_pid().unwrap(), 0x0807_0605_0403_0201);
    }
}
