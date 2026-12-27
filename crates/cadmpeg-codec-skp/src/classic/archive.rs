// SPDX-License-Identifier: Apache-2.0
//! Explicit-stack MFC `CArchive` reader for classic `SketchUp` files.
//!
//! Uses a heap frame stack instead of Rust recursion so deeply nested
//! component trees and attribute arrays cannot overflow the thread stack,
//! while charging memory and entities before every allocation.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::bytes::{assemble_f64_le, assemble_u16_le, assemble_u32_le};
use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use super::objects::{
    RawAttrValue, RawBehaviour, RawCamera, RawConnBlock, RawDib, RawDrawBase, RawInstanceKind,
    RawObject, RawRenderingOptions, RawShadowInfo, RawSlot, RawTextureBlock, SkippedCounts,
};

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
enum SlotTarget {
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
enum ConnSlot {
    Dim1,
    Dim2,
    Text,
}

#[derive(Clone, Copy)]
enum PreambleNext {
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
enum LayerGroupDest {
    Ignore,
    Slot(u32),
    Root,
}

enum ObjFrame {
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
    pub(super) unicode_strings: bool,
    pub(super) major: u32,
    pub(super) version_map: BTreeMap<String, u32>,
    pub(super) slots: Vec<RawSlot>,
    pub(super) root_layer_folder_slots: Vec<u32>,
    pub(super) skipped: SkippedCounts,
    class_slots: HashMap<String, u32>,
    pub(super) context_label: String,
    obj_depth: usize,
    max_depth: usize,
    stack: Vec<ObjFrame>,
    stack_charged_len: usize,
}

impl<'ctx, 'a> Archive<'ctx, 'a> {
    pub(super) fn new(
        ctx: &'ctx DecodeContext<'a>,
        view: View<'a>,
        unicode_strings: bool,
        major: u32,
    ) -> Self {
        let max_depth = usize::try_from(ctx.policy().limits.max_recursion_depth).unwrap_or(256);
        Self {
            ctx,
            view,
            unicode_strings,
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
        if self.unicode_strings {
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
            self.charge_bytes(byte_len, "classic UTF-16LE string")?;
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
        } else {
            let count = self.read_cstring_len()?;
            if count > MAX_SINGLE_STRING_BYTES || self.view.remaining() < count {
                return self.fail(format!("ANSI string length {count} exceeds stream"));
            }
            self.charge_bytes(count, "classic ANSI string")?;
            let raw = self.take(count)?;
            let (text, _, _) = encoding_rs::WINDOWS_1252.decode(raw);
            Ok(text.into_owned())
        }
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
        let mut pid = 0_u64;
        for bit in 0..8_u32 {
            if (mask & (1_u8 << bit)) != 0 {
                let byte = self.u8()?;
                pid |= u64::from(byte) << (bit * 8);
            }
        }
        Ok(pid)
    }

    fn skip_pid(&mut self) -> Result<(), WalkError> {
        let mask = self.u8()?;
        self.skip(usize::try_from(mask.count_ones()).unwrap_or(8))
    }

    pub(super) fn read_typed_value(&mut self, value_type: u8) -> Result<RawAttrValue, WalkError> {
        if value_type != 11 {
            return self.read_typed_scalar(value_type);
        }
        let root_count = self.u32()?;
        let root_len = self.check_count(root_count, 1, "attribute array")?;
        self.charge_bytes(
            size_of::<(Vec<RawAttrValue>, usize)>(),
            "classic attribute array stack",
        )?;
        let mut stack: Vec<(Vec<RawAttrValue>, usize)> = vec![(Vec::new(), root_len)];
        while let Some((_, rem)) = stack.last_mut() {
            if *rem == 0 {
                let Some((finished, _)) = stack.pop() else {
                    break;
                };
                let value = RawAttrValue::Array(finished);
                if let Some((parent, _)) = stack.last_mut() {
                    parent.push(value);
                } else {
                    return Ok(value);
                }
                continue;
            }
            *rem -= 1;
            self.charge_entities(1, "classic attribute array item")?;
            self.charge_bytes(size_of::<RawAttrValue>(), "classic attribute array item")?;
            let elem_type = self.u8()?;
            if elem_type == 11 {
                if stack.len() >= self.max_depth.min(MAX_ATTR_ARRAY_DEPTH) {
                    return self.fail("attribute array nesting limit exceeded");
                }
                let sub_count = self.u32()?;
                let sub_len = self.check_count(sub_count, 1, "nested attribute array")?;
                self.charge_bytes(
                    size_of::<(Vec<RawAttrValue>, usize)>(),
                    "classic attribute array stack",
                )?;
                stack.push((Vec::new(), sub_len));
            } else {
                let scalar = self.read_typed_scalar(elem_type)?;
                if let Some((curr, _)) = stack.last_mut() {
                    curr.push(scalar);
                }
            }
        }
        Ok(RawAttrValue::Array(Vec::new()))
    }

    fn read_typed_scalar(&mut self, value_type: u8) -> Result<RawAttrValue, WalkError> {
        match value_type {
            0 => Ok(RawAttrValue::Nil),
            2 => Ok(RawAttrValue::Int32(i32::from(self.u8()?))),
            3 => Ok(RawAttrValue::Int32(i32::from(self.i16()?))),
            4 => Ok(RawAttrValue::Int32(self.i32()?)),
            5 => Ok(RawAttrValue::Float64(f64::from(self.f32()?))),
            6 => Ok(RawAttrValue::Float64(self.f64()?)),
            7 => Ok(RawAttrValue::Bool(self.u8()? != 0)),
            8 => {
                let rgba = self.array::<4>()?;
                // endian-exception: reconstructed-scalar
                Ok(RawAttrValue::Int32(i32::from_le_bytes(rgba)))
            }
            9 => Ok(RawAttrValue::Time(self.u32()?)),
            10 => Ok(RawAttrValue::String(self.cstring()?)),
            12 => Ok(RawAttrValue::Length(self.f64()?)),
            17 => Ok(RawAttrValue::Point3d(self.vec3()?)),
            18 => Ok(RawAttrValue::Vector3d(self.vec3()?)),
            other => self.fail(format!("unknown CAttributeNamed value type {other}")),
        }
    }

    pub(super) fn read_inline_v3_camera(&mut self) -> Result<RawCamera, WalkError> {
        let eye = self.vec3()?;
        let target = self.vec3()?;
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

    fn read_camera_body(&mut self) -> Result<RawCamera, WalkError> {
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

    fn read_dib_body(&mut self) -> Result<RawDib, WalkError> {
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

    fn read_rendering_options_fields(&mut self) -> Result<RawRenderingOptions, WalkError> {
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

    pub(super) fn read_rendering_options_body(&mut self) -> Result<RawRenderingOptions, WalkError> {
        self.skip_inline_preamble()?;
        self.read_rendering_options_fields()
    }

    fn read_shadow_info_fields(&mut self) -> Result<RawShadowInfo, WalkError> {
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

    pub(super) fn read_shadow_info_body(&mut self) -> Result<RawShadowInfo, WalkError> {
        self.skip_inline_preamble()?;
        self.read_shadow_info_fields()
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

    fn read_draw_base_head(&mut self) -> Result<(RawDrawBase, bool), WalkError> {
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

    fn is_layer_object_tag(&self, tag: u16) -> bool {
        let layer_cs = self.class_slots.get("CLayer").copied();
        if tag == 0xFFFF {
            let unread = self.view.unread();
            if unread.len() >= 6 {
                let nlen = usize::from(assemble_u16_le([unread[4], unread[5]]));
                if unread.len() >= 6 + nlen && &unread[6..6 + nlen] == b"CLayer" {
                    return true;
                }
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

    fn is_line_style_tag(&self) -> bool {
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
                return unread.len() >= 6 + nlen && &unread[6..6 + nlen] == b"CCustomLineStyle";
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

    fn validate_obj_back_ref(
        &self,
        slot_id: u32,
        expect: Option<&'static str>,
    ) -> Result<(), WalkError> {
        let Some(slot) = self.slot(slot_id) else {
            let next = self.slots.len().checked_add(1).unwrap_or(0);
            return self.fail(format!("back-ref to unknown slot {slot_id} (next={next})"));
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

    fn push_object_start(&mut self, name: &str, slot: u32) -> Result<(), WalkError> {
        match name {
            "CAttributeContainer" => {
                self.replace_obj(
                    slot,
                    RawObject::AttrContainer {
                        attrs: None,
                        pid: 0,
                        children: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::AttrContainer)
            }
            "CAttributeNamed" => {
                self.replace_obj(
                    slot,
                    RawObject::AttrNamed {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        entries: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::AttrNamed)
            }
            "CFaceTextureCoords" => {
                self.replace_obj(
                    slot,
                    RawObject::FaceTextureCoords {
                        pid: 0,
                        front_matrix: [0.0; 9],
                        front_plane_vec: [0.0; 3],
                        back_matrix: [0.0; 9],
                        back_plane_vec: [0.0; 3],
                        front_points: Vec::new(),
                        back_points: Vec::new(),
                        front_flags: 0,
                        back_flags: 0,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::FaceTextureCoords)
            }
            "CCamera" => {
                let cam = self.read_camera_body()?;
                self.replace_obj(slot, RawObject::Camera(cam));
                Ok(())
            }
            "CDib" => {
                let dib = self.read_dib_body()?;
                self.replace_obj(slot, RawObject::Dib(dib));
                Ok(())
            }
            "CLayer" => {
                self.replace_obj(
                    slot,
                    RawObject::Layer {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        hidden: false,
                        color: None,
                        line_style: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Layer)
            }
            "CCustomLineStyle" => {
                self.replace_obj(
                    slot,
                    RawObject::CustomLineStyle {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        pattern: String::new(),
                        vals: [0.0; 3],
                    },
                );
                let double = self.major < 20;
                self.push_preamble_then(
                    slot,
                    true,
                    PreambleNext::CustomLineStyle {
                        second_preamble: double,
                    },
                )
            }
            "CMaterial" => {
                self.replace_obj(
                    slot,
                    RawObject::Material {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        color: [255, 255, 255, 255],
                        avg_color: None,
                        mat_type: 0,
                        colorize: 0,
                        transparency: 0.0,
                        use_transparency: false,
                        texture: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Material)
            }
            "CVertex" => {
                self.replace_obj(
                    slot,
                    RawObject::Vertex {
                        attrs: None,
                        pid: 0,
                        pos: [0.0; 3],
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Vertex)
            }
            "CEdge" => {
                self.replace_obj(
                    slot,
                    RawObject::Edge {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        v1: None,
                        v2: None,
                        curve: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Edge)
            }
            "CCurve" => {
                self.replace_obj(
                    slot,
                    RawObject::Curve {
                        attrs: None,
                        pid: 0,
                        declared_segments: 0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Curve)
            }
            "CArcCurve" => {
                self.replace_obj(
                    slot,
                    RawObject::ArcCurve {
                        attrs: None,
                        pid: 0,
                        declared_segments: 0,
                        center: [0.0; 3],
                        normal: [0.0; 3],
                        x_axis: [0.0; 3],
                        y_axis: [0.0; 3],
                        start_angle: 0.0,
                        end_angle: 0.0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ArcCurve)
            }
            "CEdgeUse" => {
                self.replace_obj(
                    slot,
                    RawObject::EdgeUse {
                        pid: 0,
                        edge: None,
                        reversed: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::EdgeUse)
            }
            "CLoop" => {
                self.replace_obj(
                    slot,
                    RawObject::Loop {
                        attrs: None,
                        pid: 0,
                        flags: [0, 0],
                        uses: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Loop)
            }
            "CFace" => {
                self.replace_obj(
                    slot,
                    RawObject::Face {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        plane: [0.0; 4],
                        loops: Vec::new(),
                        back_material: None,
                    },
                );
                self.push_frame(ObjFrame::AfterPreamble {
                    slot,
                    next: PreambleNext::Face,
                })?;
                if self.has_entity_preamble() {
                    self.push_frame(ObjFrame::WaitObject {
                        expect: None,
                        target: SlotTarget::PreambleAttrs(slot),
                    })?;
                }
                Ok(())
            }
            "CThumbnail" => {
                self.skipped.component_thumbnails += 1;
                self.replace_obj(slot, RawObject::Thumbnail);
                if self.major < 4 {
                    self.skip(129)?;
                    self.push_frame(ObjFrame::WaitObject {
                        expect: Some("CDib"),
                        target: SlotTarget::Ignore,
                    })?;
                    Ok(())
                } else {
                    self.push_preamble_then(slot, false, PreambleNext::Thumbnail)
                }
            }
            "CComponentDefinition" => {
                self.replace_obj(
                    slot,
                    RawObject::ComponentDefinition {
                        attrs: None,
                        pid: 0,
                        layers: Vec::new(),
                        active_layer: None,
                        entities: Vec::new(),
                        active_section: None,
                        guid: [0; 16],
                        name: String::new(),
                        description: String::new(),
                        path: String::new(),
                        timestamp: 0,
                        behaviour: RawBehaviour::default(),
                        kind: 0,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::ComponentDefinition)
            }
            "CComponentInstance" | "CGroup" | "CImage" => {
                let kind = match name {
                    "CGroup" => RawInstanceKind::Group,
                    "CImage" => RawInstanceKind::Image,
                    _ => RawInstanceKind::Component,
                };
                self.replace_obj(
                    slot,
                    RawObject::Instance {
                        attrs: None,
                        pid: 0,
                        inst_kind: kind,
                        draw: RawDrawBase::default(),
                        definition: None,
                        transform: [0.0; 13],
                        name: None,
                        guid: None,
                    },
                );
                self.push_frame(ObjFrame::AfterPreamble {
                    slot,
                    next: PreambleNext::Instance(kind),
                })?;
                if self.has_entity_preamble() {
                    let expect = if kind == RawInstanceKind::Image {
                        Some("CAttributeContainer")
                    } else {
                        None
                    };
                    self.push_frame(ObjFrame::WaitObject {
                        expect,
                        target: SlotTarget::PreambleAttrs(slot),
                    })?;
                }
                Ok(())
            }
            "CRelationship" => {
                self.skipped.relationships += 1;
                self.replace_obj(slot, RawObject::Relationship);
                self.push_preamble_then(slot, true, PreambleNext::Relationship)
            }
            "CConstructionLine" => {
                self.replace_obj(
                    slot,
                    RawObject::ConstructionLine {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        point: [0.0; 3],
                        direction: [0.0; 3],
                        start_param: 0.0,
                        end_param: 0.0,
                        stipple: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ConstructionLine)
            }
            "CConstructionPoint" => {
                self.replace_obj(
                    slot,
                    RawObject::ConstructionPoint {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        position: [0.0; 3],
                        from_position: [0.0; 3],
                        display_as_line: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ConstructionPoint)
            }
            "CSectionPlane" => {
                self.replace_obj(
                    slot,
                    RawObject::SectionPlane {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        plane: [0.0; 4],
                        name: String::new(),
                        symbol: String::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::SectionPlane)
            }
            "CSkFont" => {
                self.replace_obj(
                    slot,
                    RawObject::SkFont {
                        face: String::new(),
                        bold: false,
                        italic: false,
                        point_size: None,
                        use_world_size: false,
                        world_size: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::SkFont)
            }
            "CDimensionLinear" => {
                self.replace_obj(
                    slot,
                    RawObject::DimensionLinear {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        text: String::new(),
                        font: None,
                        c1: empty_conn(),
                        c2: empty_conn(),
                        normal: [0.0; 3],
                        plane_x: [1.0, 0.0, 0.0],
                        axis: 0,
                        offset: 0.0,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::DimensionLinear)
            }
            "CDimensionRadial" => {
                self.replace_obj(
                    slot,
                    RawObject::DimensionRadial {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        text: String::new(),
                        font: None,
                        curve_slot: None,
                        leader: [0.0; 2],
                        is_diameter: false,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::DimensionRadial)
            }
            "CPolyline3d" => {
                self.skipped.polylines += 1;
                self.replace_obj(slot, RawObject::Polyline3d);
                self.push_preamble_then(slot, true, PreambleNext::Polyline3d)
            }
            "CBackgroundImage" => {
                self.skipped.background_images += 1;
                self.replace_obj(slot, RawObject::BackgroundImage);
                self.push_preamble_then(slot, false, PreambleNext::BackgroundImage)
            }
            "CLayerGroup" => {
                self.replace_obj(
                    slot,
                    RawObject::LayerGroup {
                        pid: 0,
                        name: String::new(),
                        subfolders: Vec::new(),
                        layers: Vec::new(),
                        visible: true,
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::LayerGroup)
            }
            "CText" => {
                self.replace_obj(
                    slot,
                    RawObject::Text {
                        attrs: None,
                        pid: 0,
                        draw: RawDrawBase::default(),
                        font: None,
                        screen: [0.0; 2],
                        conn: empty_conn(),
                        leader: [0.0; 3],
                        view_normal: [0.0; 3],
                        leader_type: 0,
                        arrow_type: 0,
                        display_leader: false,
                        text: String::new(),
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::Text)
            }
            "CSkpStyle" => {
                self.replace_obj(
                    slot,
                    RawObject::Style {
                        attrs: None,
                        pid: 0,
                        guid: [0; 16],
                        src_path: String::new(),
                        name: String::new(),
                        description: String::new(),
                        properties: BTreeMap::new(),
                        pending_wm_key: None,
                        pending_wms: Vec::new(),
                    },
                );
                self.push_preamble_then(slot, false, PreambleNext::Style)
            }
            "CViewPage" => {
                self.replace_obj(
                    slot,
                    RawObject::ViewPage {
                        attrs: None,
                        pid: 0,
                        name: String::new(),
                        description: String::new(),
                        flags: 0,
                        camera: None,
                        inline_camera: None,
                        rendering_options: None,
                        style: None,
                        shadow_info: None,
                        hidden_entities: Vec::new(),
                        hidden_layers: Vec::new(),
                        active_sections: Vec::new(),
                        include_in_animation: true,
                        transition_time: None,
                        delay_time: None,
                    },
                );
                self.push_preamble_then(slot, true, PreambleNext::ViewPage)
            }
            "CWatermark" => {
                self.skipped.watermarks += 1;
                self.replace_obj(slot, RawObject::Watermark);
                self.push_preamble_then(slot, false, PreambleNext::Watermark)
            }
            "CSchemaZipFile" => {
                let dir_path = self.cstring()?;
                let schema_name = self.cstring()?;
                let zlen = self.u32()?;
                let len = self.check_count(zlen, 1, "CSchemaZipFile zip payload")?;
                self.skip(len)?;
                self.skipped.schema_payloads += 1;
                self.replace_obj(
                    slot,
                    RawObject::SchemaZipFile {
                        dir_path,
                        schema_name,
                    },
                );
                Ok(())
            }
            other => self.fail(format!("no reader for classic MFC class {other}")),
        }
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
                if depth_cost && self.obj_depth > 0 {
                    self.obj_depth -= 1;
                }
                Ok(())
            }
            ObjFrame::WaitObject { expect, target } => {
                // discarded-value: begin_object_tag assigns the slot to `target` directly
                let _ = self.begin_object_tag(expect, Some(target))?;
                Ok(())
            }
            ObjFrame::AfterPreamble { slot, next } => self.after_preamble(slot, next),
            ObjFrame::AttrContainerChildren { slot } => {
                if self.peek_u16()? == 0 {
                    self.skip(2)?;
                    return Ok(());
                }
                self.charge_entities(1, "classic attribute container child")?;
                self.push_frame(ObjFrame::AttrContainerChildren { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: None,
                    target: SlotTarget::AttrContainerChild(slot),
                })?;
                Ok(())
            }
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
                if self.unicode_strings && !self.has_utf16_marker() {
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
                self.skipped.layer_textures += 1;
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
                if self.unicode_strings && !self.has_utf16_marker() {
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
                    self.push_frame(ObjFrame::FaceLoops {
                        slot,
                        remaining: remaining - 1,
                    })?;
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
                    self.push_frame(ObjFrame::DefLayers {
                        slot,
                        remaining: remaining - 1,
                    })?;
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
                    self.push_frame(ObjFrame::DefEntities {
                        slot,
                        remaining: remaining - 1,
                    })?;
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
                    self.push_frame(ObjFrame::DefRels {
                        slot,
                        remaining: remaining - 1,
                    })?;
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
                let behaviour = decode_behaviour(beh_bytes, self.major);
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
                let name = if self.major >= 5 || (self.unicode_strings && self.has_utf16_marker()) {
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
                let sname = if self.unicode_strings && self.has_utf16_marker() {
                    self.cstring()?
                } else {
                    String::new()
                };
                let symbol = if self.unicode_strings && self.has_utf16_marker() {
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
                    self.push_frame(ObjFrame::StyleDibs {
                        slot,
                        remaining: remaining - 1,
                    })?;
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CDib"),
                    target: SlotTarget::Ignore,
                })?;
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
                            self.skipped.scene_thumbnails += 1;
                        }
                    }
                }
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
                    self.push_frame(ObjFrame::LayerGroupSubs {
                        dest,
                        remaining: remaining - 1,
                    })?;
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
                    self.skipped.text_path1 += u64::from(n1);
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
                        self.skipped.conn_path2 += u64::from(n2);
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
                    self.push_frame(ObjFrame::ConnPathLoop {
                        slot,
                        which,
                        is_second,
                        remaining: remaining - 1,
                    })?;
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
                if nvals > 16 {
                    return self.fail(format!("implausible CSkpStyle nvals {nvals} for id {oid}"));
                }
                self.push_frame(ObjFrame::StyleItems {
                    slot,
                    remaining: remaining - 1,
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
                    self.skipped.style_sketchy += 1;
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
                    self.push_frame(ObjFrame::StyleWatermarks {
                        slot,
                        remaining: remaining - 1,
                    })?;
                }
                self.push_frame(ObjFrame::WaitObject {
                    expect: Some("CWatermark"),
                    target: SlotTarget::StyleWatermark(slot),
                })?;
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
                    self.skipped.scene_axes += 1;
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
                if active_sections.len() > 1 {
                    self.skipped.scene_extra_active_sections +=
                        u64_from_index(active_sections.len() - 1);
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
        }
    }

    fn push_def_entities(&mut self, slot: u32) -> Result<(), WalkError> {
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

    fn maybe_push_layer_line_style(&mut self, slot: u32) -> Result<(), WalkError> {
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
            PreambleNext::AttrContainer => {
                self.push_frame(ObjFrame::AttrContainerChildren { slot })
            }
            PreambleNext::AttrNamed => {
                self.skip(4)?; // dict header word
                let dname = self.cstring()?;
                let mut entries = Vec::new();
                loop {
                    self.charge_entities(1, "classic attribute entry")?;
                    let key = self.cstring()?;
                    if key.is_empty() {
                        break;
                    }
                    let ty = self.u8()?;
                    let val = self.read_typed_value(ty)?;
                    self.charge_bytes(
                        size_of::<(String, RawAttrValue)>(),
                        "classic attribute entry pair",
                    )?;
                    entries.push((key, val));
                }
                if self.schema_of("CAttributeNamed") >= 1 || self.major >= 7 {
                    self.skip(4)?;
                }
                if let Some(RawObject::AttrNamed {
                    name, entries: dst, ..
                }) = self.obj_mut(slot)
                {
                    *name = dname;
                    *dst = entries;
                }
                Ok(())
            }
            PreambleNext::FaceTextureCoords => {
                self.skip(4)?; // unknown word
                let a = self.f64s::<24>()?;
                let mut pts = [Vec::new(), Vec::new()];
                for bucket in &mut pts {
                    let count = self.u32()?;
                    let len = self.check_count(count, 32, "CFaceTextureCoords points")?;
                    self.charge_array_bytes(
                        len,
                        size_of::<[f64; 4]>(),
                        "classic face texture pins",
                    )?;
                    bucket.try_reserve_exact(len).map_err(|_| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CFaceTextureCoords pin allocation failed".to_owned(),
                    })?;
                    for _ in 0..len {
                        bucket.push(self.f64s::<4>()?);
                    }
                }
                let ff = self.u32()?;
                let bf = self.u32()?;
                if let Some(RawObject::FaceTextureCoords {
                    front_matrix,
                    front_plane_vec,
                    back_matrix,
                    back_plane_vec,
                    front_points,
                    back_points,
                    front_flags,
                    back_flags,
                    ..
                }) = self.obj_mut(slot)
                {
                    *front_matrix = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8]];
                    *front_plane_vec = [a[9], a[10], a[11]];
                    *back_matrix = [
                        a[12], a[13], a[14], a[15], a[16], a[17], a[18], a[19], a[20],
                    ];
                    *back_plane_vec = [a[21], a[22], a[23]];
                    *front_points = std::mem::take(&mut pts[0]);
                    *back_points = std::mem::take(&mut pts[1]);
                    *front_flags = ff;
                    *back_flags = bf;
                }
                Ok(())
            }
            PreambleNext::Layer => {
                let lname = self.cstring()?;
                let mut mid = Vec::new();
                let max_mid = if self.unicode_strings { 8 } else { 4 };
                while mid.len() < max_mid && !(self.unicode_strings && self.has_utf16_marker()) {
                    mid.push(self.u8()?);
                }
                let hidden = mid.first().copied().unwrap_or(0) != 0;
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
                    self.skipped.layer_textures += 1;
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
            PreambleNext::Style => {
                let guid = self.array::<16>()?;
                let src_path = self.cstring()?;
                self.skip(4)?; // style version
                let sname = self.cstring()?;
                let desc = self.cstring()?;
                let count = self.u32()?;
                if count > 1000 {
                    return self.fail(format!("implausible CSkpStyle option count {count}"));
                }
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
        }
    }

    fn begin_conn_block(&mut self, slot: u32, which: ConnSlot) -> Result<(), WalkError> {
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

    fn conn_mut(&mut self, slot: u32, which: ConnSlot) -> Option<&mut RawConnBlock> {
        match (self.obj_mut(slot), which) {
            (Some(RawObject::DimensionLinear { c1, .. }), ConnSlot::Dim1) => Some(c1),
            (Some(RawObject::DimensionLinear { c2, .. }), ConnSlot::Dim2) => Some(c2),
            (Some(RawObject::Text { conn, .. }), ConnSlot::Text) => Some(conn),
            _ => None,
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

    fn read_style_value_text(&mut self, ty: u32) -> Result<String, WalkError> {
        match ty {
            1 => Ok(if self.u8()? != 0 { "1" } else { "0" }.to_owned()),
            3 => Ok(self.i16()?.to_string()),
            4 | 5 => Ok(self.u32()?.to_string()),
            6 => Ok(format!("{}", self.f32()?)),
            7 => Ok(format!("{}", self.f64()?)),
            other => self.fail(format!("unknown CSkpStyle value type {other}")),
        }
    }

    fn set_obj_pid(&mut self, slot: u32, pid: u64) {
        let Some(obj) = self.obj_mut(slot) else {
            return;
        };
        match obj {
            RawObject::AttrContainer { pid: p, .. }
            | RawObject::AttrNamed { pid: p, .. }
            | RawObject::FaceTextureCoords { pid: p, .. }
            | RawObject::Layer { pid: p, .. }
            | RawObject::CustomLineStyle { pid: p, .. }
            | RawObject::Material { pid: p, .. }
            | RawObject::Vertex { pid: p, .. }
            | RawObject::Edge { pid: p, .. }
            | RawObject::Curve { pid: p, .. }
            | RawObject::ArcCurve { pid: p, .. }
            | RawObject::EdgeUse { pid: p, .. }
            | RawObject::Loop { pid: p, .. }
            | RawObject::Face { pid: p, .. }
            | RawObject::ComponentDefinition { pid: p, .. }
            | RawObject::Instance { pid: p, .. }
            | RawObject::ConstructionLine { pid: p, .. }
            | RawObject::ConstructionPoint { pid: p, .. }
            | RawObject::SectionPlane { pid: p, .. }
            | RawObject::DimensionLinear { pid: p, .. }
            | RawObject::DimensionRadial { pid: p, .. }
            | RawObject::LayerGroup { pid: p, .. }
            | RawObject::Text { pid: p, .. }
            | RawObject::Style { pid: p, .. }
            | RawObject::ViewPage { pid: p, .. } => *p = pid,
            _ => {}
        }
    }

    fn assign_slot(&mut self, target: SlotTarget, val: Option<u32>) -> Result<(), WalkError> {
        match target {
            SlotTarget::Ignore => {}
            SlotTarget::AttrContainerChild(parent) => {
                if let Some(child_id) = val {
                    match self.slot(child_id) {
                        Some(RawSlot::Obj { name, .. })
                            if name == "CAttributeNamed" || name == "CFaceTextureCoords" => {}
                        Some(RawSlot::Obj { name, .. }) => {
                            return self
                                .fail(format!("unexpected child {name} in CAttributeContainer"));
                        }
                        _ => {}
                    }
                    if let Some(RawObject::AttrContainer { children, .. }) = self.obj_mut(parent) {
                        children.push(child_id);
                    }
                }
            }
            SlotTarget::PreambleAttrs(owner) => {
                if let Some(
                    RawObject::AttrContainer { attrs, .. }
                    | RawObject::AttrNamed { attrs, .. }
                    | RawObject::Layer { attrs, .. }
                    | RawObject::CustomLineStyle { attrs, .. }
                    | RawObject::Material { attrs, .. }
                    | RawObject::Vertex { attrs, .. }
                    | RawObject::Edge { attrs, .. }
                    | RawObject::Curve { attrs, .. }
                    | RawObject::ArcCurve { attrs, .. }
                    | RawObject::Loop { attrs, .. }
                    | RawObject::Face { attrs, .. }
                    | RawObject::ComponentDefinition { attrs, .. }
                    | RawObject::Instance { attrs, .. }
                    | RawObject::ConstructionLine { attrs, .. }
                    | RawObject::ConstructionPoint { attrs, .. }
                    | RawObject::SectionPlane { attrs, .. }
                    | RawObject::DimensionLinear { attrs, .. }
                    | RawObject::DimensionRadial { attrs, .. }
                    | RawObject::Text { attrs, .. }
                    | RawObject::Style { attrs, .. }
                    | RawObject::ViewPage { attrs, .. },
                ) = self.obj_mut(owner)
                {
                    *attrs = val;
                }
            }
            SlotTarget::DrawLayer(owner) => {
                if let Some(
                    RawObject::Edge { draw, .. }
                    | RawObject::Face { draw, .. }
                    | RawObject::Instance { draw, .. }
                    | RawObject::ConstructionLine { draw, .. }
                    | RawObject::ConstructionPoint { draw, .. }
                    | RawObject::SectionPlane { draw, .. }
                    | RawObject::DimensionLinear { draw, .. }
                    | RawObject::DimensionRadial { draw, .. }
                    | RawObject::Text { draw, .. },
                ) = self.obj_mut(owner)
                {
                    draw.layer_slot = val;
                }
            }
            SlotTarget::EdgeV1(edge) => {
                if let Some(RawObject::Edge { v1, .. }) = self.obj_mut(edge) {
                    *v1 = val;
                }
            }
            SlotTarget::EdgeV2(edge) => {
                if let Some(RawObject::Edge { v2, .. }) = self.obj_mut(edge) {
                    *v2 = val;
                }
            }
            SlotTarget::EdgeCurve(edge) => {
                if let Some(cid) = val {
                    match self.slot(cid) {
                        Some(RawSlot::Obj { name, .. })
                            if name == "CCurve" || name == "CArcCurve" => {}
                        Some(RawSlot::Obj { name, .. }) => {
                            return self.fail(format!("CEdge curve resolved to {name}"));
                        }
                        _ => {}
                    }
                }
                if let Some(RawObject::Edge { curve, .. }) = self.obj_mut(edge) {
                    *curve = val;
                }
            }
            SlotTarget::EdgeUseEdge(use_slot) => {
                if let Some(RawObject::EdgeUse { edge, .. }) = self.obj_mut(use_slot) {
                    *edge = val;
                }
            }
            SlotTarget::LoopUse(loop_slot) => {
                if let (Some(u), Some(RawObject::Loop { uses, .. })) =
                    (val, self.obj_mut(loop_slot))
                {
                    uses.push(u);
                }
            }
            SlotTarget::FaceLoop(face_slot) => {
                if let (Some(l), Some(RawObject::Face { loops, .. })) =
                    (val, self.obj_mut(face_slot))
                {
                    loops.push(l);
                }
            }
            SlotTarget::LayerLineStyle(layer_slot) => {
                if let Some(RawObject::Layer { line_style, .. }) = self.obj_mut(layer_slot) {
                    *line_style = val;
                }
            }
            SlotTarget::MaterialTexDib(mat_slot) => {
                if let Some(RawObject::Material { texture, .. }) = self.obj_mut(mat_slot) {
                    *texture = Some(RawTextureBlock {
                        dib_slot: val,
                        inline_dib: None,
                        width_inches: 0.0,
                        height_inches: 0.0,
                        filename: String::new(),
                        colorize: 0,
                    });
                }
            }
            SlotTarget::DefLayer(def) => {
                if let (Some(l), Some(RawObject::ComponentDefinition { layers, .. })) =
                    (val, self.obj_mut(def))
                {
                    layers.push(l);
                }
            }
            SlotTarget::DefActiveLayer(def) => {
                if let Some(RawObject::ComponentDefinition { active_layer, .. }) = self.obj_mut(def)
                {
                    *active_layer = val;
                }
            }
            SlotTarget::DefEntity(def) => {
                if let (Some(e), Some(RawObject::ComponentDefinition { entities, .. })) =
                    (val, self.obj_mut(def))
                {
                    entities.push(e);
                }
            }
            SlotTarget::InstDef(inst) => {
                if let Some(RawObject::Instance { definition, .. }) = self.obj_mut(inst) {
                    *definition = val;
                }
            }
            SlotTarget::DimFont(dim) => {
                if let Some(RawObject::DimensionLinear { font, .. }) = self.obj_mut(dim) {
                    *font = val;
                }
            }
            SlotTarget::TextFont(txt) => {
                if let Some(RawObject::Text { font, .. }) = self.obj_mut(txt) {
                    *font = val;
                }
            }
            SlotTarget::ConnTarget(owner, which) => {
                if let Some(conn) = self.conn_mut(owner, which) {
                    conn.target_slot = val;
                }
            }
            SlotTarget::ConnPath1(owner, which) => {
                if let (Some(id), Some(conn)) = (val, self.conn_mut(owner, which)) {
                    conn.path1.push(id);
                }
            }
            SlotTarget::ConnPath2(owner, which) => {
                if let (Some(id), Some(conn)) = (val, self.conn_mut(owner, which)) {
                    conn.path2.push(id);
                }
            }
            SlotTarget::StyleWatermark(style_slot) => {
                if let (Some(id), Some(RawObject::Style { pending_wms, .. })) =
                    (val, self.obj_mut(style_slot))
                {
                    pending_wms.push(id);
                }
            }
            SlotTarget::PageCamera(pg) => {
                if let Some(RawObject::ViewPage { camera, .. }) = self.obj_mut(pg) {
                    *camera = val;
                }
            }
            SlotTarget::PageStyle(pg) => {
                if let Some(RawObject::ViewPage { style, .. }) = self.obj_mut(pg) {
                    *style = val;
                }
            }
            SlotTarget::LayerGroupChild(parent) => {
                if let (Some(id), Some(RawObject::LayerGroup { subfolders, .. })) =
                    (val, self.obj_mut(parent))
                {
                    subfolders.push(id);
                }
            }
            SlotTarget::RootLayerGroupChild => {
                if let Some(id) = val {
                    self.root_layer_folder_slots.push(id);
                }
            }
            SlotTarget::DimRadFont(dim) => {
                if let Some(RawObject::DimensionRadial { font, .. }) = self.obj_mut(dim) {
                    *font = val;
                }
            }
        }
        Ok(())
    }
}

fn empty_conn() -> RawConnBlock {
    RawConnBlock {
        kind: 0,
        params: [0.0; 3],
        target_slot: None,
        extra_slot: None,
        path1: Vec::new(),
        path2: Vec::new(),
    }
}

fn decode_behaviour(bytes: &[u8], major: u32) -> RawBehaviour {
    let mut beh = crate::model::DefBehaviour::default();
    if bytes.is_empty() {
        return RawBehaviour { value: beh };
    }
    beh.set_is_2d(bytes[0] != 0);
    if major >= 7 && bytes.len() >= 5 {
        let len = bytes.len();
        let face_me = bytes[len - 5];
        beh.set_always_face_camera((face_me & 0x01) != 0);
        beh.set_shadows_face_sun((face_me & 0x02) != 0);
        if let Ok(raw) = <[u8; 4]>::try_from(&bytes[len - 4..len]) {
            beh.no_scale_mask = assemble_u32_le(raw);
        }
    }
    if bytes.len() >= 30 && major >= 17 {
        beh.set_cuts_opening(bytes[28] != 0);
        beh.snap_to = u32::from(bytes[29]);
    }
    RawBehaviour { value: beh }
}

fn read_u32_at(slice: &[u8], offset: usize) -> Result<u32, WalkError> {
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

fn read_f64_at(slice: &[u8], offset: usize) -> Result<f64, WalkError> {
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

fn read_vec3_at(slice: &[u8], offset: usize) -> Result<[f64; 3], WalkError> {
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

fn read_f64_opt(slice: &[u8], offset: usize) -> Option<f64> {
    let val = read_f64_at(slice, offset).ok()?;
    (val.is_finite() && val >= 0.0).then_some(val)
}
