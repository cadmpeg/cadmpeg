// SPDX-License-Identifier: Apache-2.0
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::native::bytes::NativeBytes;

use crate::bytes::skip_empty_prologue;
use cadmpeg_core::decode::{u64_from_index, View};

use super::references::DesignClassTag;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{FinitePoint3, NondegenerateImageBounds, PerpendicularUnitPlaneFrame};
use serde::{Deserialize, Serialize};

pub mod geometry_layout;
use geometry_layout::DesignCanvasGeometryLayout;

use crate::records::DESIGN_LENGTH_TO_MILLIMETRE;

#[derive(Debug, Clone, PartialEq)]
pub struct DesignCanvasGeometryPayload {
    opacity: f32,
    origin_centimetres: [FiniteReal; 3],
    frame: PerpendicularUnitPlaneFrame,
}
impl TryFrom<&[u8]> for DesignCanvasGeometryPayload {
    type Error = String;
    fn try_from(bytes: &[u8]) -> Result<Self, Self::Error> {
        if bytes.len() != 77 {
            return Err("geometry_payload must contain 77 bytes".into());
        }
        let mut view = cadmpeg_core::decode::View::over_retained(bytes);
        let opacity = view
            .req_f32_le()
            .map_err(|error| format!("geometry_payload: {error:?}"))?;
        let reserved = view
            .req_u8()
            .map_err(|error| format!("geometry_payload: {error:?}"))?;
        if Fraction::new(f64::from(opacity)).is_none() || reserved != 0 {
            return Err(
                "geometry_payload must contain normalized finite opacity and a zero reserved byte"
                    .into(),
            );
        }
        let mut vector = || -> Result<[f64; 3], String> {
            Ok([
                view.req_f64_le()
                    .map_err(|error| format!("geometry_payload: {error:?}"))?,
                view.req_f64_le()
                    .map_err(|error| format!("geometry_payload: {error:?}"))?,
                view.req_f64_le()
                    .map_err(|error| format!("geometry_payload: {error:?}"))?,
            ])
        };
        let [origin_x, origin_y, origin_z] = vector()?;
        let u_components = vector()?;
        let v_components = vector()?;
        let invalid_frame = || {
            "geometry_payload must contain a finite origin and an admitted orthonormal frame"
                .to_owned()
        };
        let origin_centimetres = [
            FiniteReal::new(origin_x).ok_or_else(invalid_frame)?,
            FiniteReal::new(origin_y).ok_or_else(invalid_frame)?,
            FiniteReal::new(origin_z).ok_or_else(invalid_frame)?,
        ];
        let origin = FinitePoint3::new(Point3::new(
            origin_x * DESIGN_LENGTH_TO_MILLIMETRE,
            origin_y * DESIGN_LENGTH_TO_MILLIMETRE,
            origin_z * DESIGN_LENGTH_TO_MILLIMETRE,
        ))
        .ok_or_else(invalid_frame)?;
        let u_axis = UnitVector3::new(Vector3::from(u_components)).ok_or_else(invalid_frame)?;
        let v_axis = UnitVector3::new(Vector3::from(v_components)).ok_or_else(invalid_frame)?;
        let frame = PerpendicularUnitPlaneFrame::from_parts(origin, u_axis, v_axis)
            .ok_or_else(invalid_frame)?;
        Ok(Self {
            opacity,
            origin_centimetres,
            frame,
        })
    }
}
impl DesignCanvasGeometryPayload {
    pub fn decoded(&self) -> (f32, PerpendicularUnitPlaneFrame) {
        (self.opacity, self.frame)
    }
    fn bytes(&self) -> [u8; 77] {
        let mut bytes = [0; 77];
        bytes[..4].copy_from_slice(&self.opacity.to_le_bytes());
        let u_axis = self.frame.u_axis();
        let v_axis = self.frame.v_axis();
        for (slot, value) in bytes[5..].chunks_exact_mut(8).zip(
            self.origin_centimetres
                .into_iter()
                .map(FiniteReal::get)
                .chain([u_axis.as_raw().x, u_axis.as_raw().y, u_axis.as_raw().z])
                .chain([v_axis.as_raw().x, v_axis.as_raw().y, v_axis.as_raw().z]),
        ) {
            slot.copy_from_slice(&value.to_le_bytes());
        }
        bytes
    }
}

const EPS_CANVAS_BOUNDARY_CLOSURE: f64 = 64.0 * f64::EPSILON;
const EPS_CANVAS_BOUNDARY_ORTHOGONAL: f64 = 64.0 * f64::EPSILON;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DesignCanvasBounds {
    segments: [[Point2; 2]; 2],
}
/// The step from one corner to the next, and its length.
fn side(from: Point2, to: Point2) -> (Point2, f64) {
    let step = Point2::new(to.u - from.u, to.v - from.v);
    (step, step.u.hypot(step.v))
}

impl TryFrom<[[Point2; 2]; 2]> for DesignCanvasBounds {
    type Error = String;
    fn try_from(segments: [[Point2; 2]; 2]) -> Result<Self, Self::Error> {
        if segments.iter().flatten().any(|point| !point.is_finite()) {
            return Err("boundary_segments must contain finite coordinates".into());
        }
        let [[origin_corner, width_corner], [height_corner, opposite_corner]] = segments;
        let (width_delta, width) = side(origin_corner, width_corner);
        let (height_delta, height) = side(origin_corner, height_corner);
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return Err("boundary_segments must have finite nonzero image axes".into());
        }
        let dot = (width_delta.u / width) * (height_delta.u / height)
            + (width_delta.v / width) * (height_delta.v / height);
        let close = |actual: f64, expected: f64| {
            expected.is_finite()
                && (actual - expected).abs()
                    <= EPS_CANVAS_BOUNDARY_CLOSURE * actual.abs().max(expected.abs()).max(1.0)
        };
        if dot.abs() > EPS_CANVAS_BOUNDARY_ORTHOGONAL
            || !close(opposite_corner.u, width_corner.u + height_delta.u)
            || !close(opposite_corner.v, width_corner.v + height_delta.v)
        {
            return Err("boundary_segments must form an ordered rectangle".into());
        }
        Ok(Self { segments })
    }
}
impl DesignCanvasBounds {
    fn segments(self) -> [[Point2; 2]; 2] {
        self.segments
    }

    pub fn image_placement(
        self,
        plane: PerpendicularUnitPlaneFrame,
    ) -> Result<(PerpendicularUnitPlaneFrame, NondegenerateImageBounds), String> {
        let [[origin_corner, width_corner], [height_corner, _]] = self.segments;
        let (width_delta, width) = side(origin_corner, width_corner);
        let (height_delta, height) = side(origin_corner, height_corner);
        let plane_u = *plane.u_axis().as_raw();
        let plane_v = *plane.v_axis().as_raw();
        let origin = plane
            .origin()
            .get()
            .translated(plane_u, origin_corner.u * DESIGN_LENGTH_TO_MILLIMETRE)
            .translated(plane_v, origin_corner.v * DESIGN_LENGTH_TO_MILLIMETRE);
        let u_part_a = plane_u.scale(width_delta.u / width);
        let u_part_b = plane_v.scale(width_delta.v / width);
        let v_part_a = plane_u.scale(height_delta.u / height);
        let v_part_b = plane_v.scale(height_delta.v / height);
        let frame = PerpendicularUnitPlaneFrame::new(
            origin,
            cadmpeg_ir::math::Vector3::new(
                u_part_a.x + u_part_b.x,
                u_part_a.y + u_part_b.y,
                u_part_a.z + u_part_b.z,
            ),
            cadmpeg_ir::math::Vector3::new(
                v_part_a.x + v_part_b.x,
                v_part_a.y + v_part_b.y,
                v_part_a.z + v_part_b.z,
            ),
        )
        .ok_or("Canvas image frame must be finite and orthonormal")?;
        let bounds = NondegenerateImageBounds::new([
            Point2::new(0.0, 0.0),
            Point2::new(
                width * DESIGN_LENGTH_TO_MILLIMETRE,
                height * DESIGN_LENGTH_TO_MILLIMETRE,
            ),
        ])
        .ok_or("Canvas image dimensions must be finite and positive")?;
        Ok((frame, bounds))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DesignCanvasPrologue {
    layout: DesignCanvasGeometryLayout,
    first_flag: bool,
    visible: bool,
}
impl TryFrom<[u8; 15]> for DesignCanvasPrologue {
    type Error = String;
    fn try_from(bytes: [u8; 15]) -> Result<Self, Self::Error> {
        Self::from_layout(DesignCanvasGeometryLayout::Modern, &bytes)
    }
}
impl DesignCanvasPrologue {
    pub fn from_layout(layout: DesignCanvasGeometryLayout, bytes: &[u8]) -> Result<Self, String> {
        let length = layout
            .offsets()
            .first_boundary
            .checked_sub(11)
            .ok_or("geometry_prologue offset precedes fixed header")?;
        if bytes.len() != length || !matches!(bytes.last(), Some(0 | 1)) {
            return Err("geometry_prologue must match its layout and visibility Boolean".into());
        }
        let first_flag_at = if layout.expanded() { 14 } else { 10 };
        let mut view = View::over_retained(bytes);
        let fields = skip_empty_prologue(&mut view)
            .filter(|()| view.position() == first_flag_at)
            .and_then(|()| bytes.get(first_flag_at..));
        let valid = match layout {
            DesignCanvasGeometryLayout::Legacy | DesignCanvasGeometryLayout::TypedLegacy => {
                fields.is_some_and(|fields| fields.starts_with(&[0, 0]))
            }
            DesignCanvasGeometryLayout::Transitional
            | DesignCanvasGeometryLayout::TypedTransitional => {
                fields.is_some_and(|fields| fields.starts_with(&[1, 0, 0]))
            }
            _ => matches!(fields, Some([0 | 1, 0, 0, 0, ..])),
        };
        if !valid {
            return Err("geometry_prologue must contain its fixed bytes and Boolean flags".into());
        }
        Ok(Self {
            layout,
            first_flag: bytes[first_flag_at] != 0,
            visible: bytes
                .get(length.checked_sub(1).ok_or("geometry_prologue is empty")?)
                .is_some_and(|&byte| byte != 0),
        })
    }
    pub fn visible(self) -> bool {
        self.visible
    }
    fn bytes(self) -> Vec<u8> {
        let mut bytes = match self.layout {
            DesignCanvasGeometryLayout::Legacy | DesignCanvasGeometryLayout::TypedLegacy => {
                [0; 13].to_vec()
            }
            DesignCanvasGeometryLayout::Transitional
            | DesignCanvasGeometryLayout::TypedTransitional => {
                let mut bytes = [0; 14].to_vec();
                bytes[10] = 1;
                bytes
            }
            DesignCanvasGeometryLayout::Expanded
            | DesignCanvasGeometryLayout::ExpandedPlaneless => {
                let mut bytes = [0; 19].to_vec();
                bytes[9] = 1;
                bytes[14] = u8::from(self.first_flag);
                bytes
            }
            _ => {
                let mut bytes = [0; 15].to_vec();
                bytes[10] = u8::from(self.first_flag);
                bytes
            }
        };
        if let Some(last) = bytes.last_mut() {
            *last = u8::from(self.visible);
        }
        bytes
    }
}

const CANVAS_IMAGE_ASSET_PREFIX_BYTES: u64 = 25;

#[derive(Debug, Clone, PartialEq)]
pub struct DesignCanvasGeometry {
    class_tags: [String; 2],
    record_index: u32,
    byte_offset: u64,
    label: String,
    pub prologue: DesignCanvasPrologue,
    pub boundary: DesignCanvasBounds,
    pub second_boundary_flag: bool,
    pub payload: DesignCanvasGeometryPayload,
}
impl DesignCanvasGeometry {
    pub fn new(
        class_tags: [String; 2],
        record_index: u32,
        byte_offset: u64,
        label: String,
        prologue: DesignCanvasPrologue,
        boundary: DesignCanvasBounds,
        payload: DesignCanvasGeometryPayload,
    ) -> Result<Self, String> {
        for (name, tag) in ["geometry_class_tag", "paired_geometry_class_tag"]
            .into_iter()
            .zip(&class_tags)
        {
            if tag.is_empty() || !tag.bytes().all(|byte| byte.is_ascii_graphic()) {
                return Err(format!("{name} must contain printable ASCII characters"));
            }
        }
        if label.is_empty() {
            return Err("label must be nonempty".into());
        }
        let units = u32::try_from(label.encode_utf16().count())
            .map_err(|_| "label UTF-16 count must fit u32")?;
        let frame_length = u64::from(units)
            .checked_mul(2)
            .and_then(|len| u64_from_index(prologue.layout.offsets().prefix).checked_add(len))
            .ok_or("canvas geometry frame length overflows")?;
        byte_offset
            .checked_add(frame_length)
            .and_then(|end| end.checked_add(prologue.layout.paired_len()))
            .ok_or("geometry_byte_offset and label must leave a complete paired geometry record")?;
        Ok(Self {
            class_tags,
            record_index,
            byte_offset,
            label,
            prologue,
            boundary,
            second_boundary_flag: prologue.layout != DesignCanvasGeometryLayout::Legacy,
            payload,
        })
    }
    pub fn with_second_boundary_flag(mut self, flag: bool) -> Result<Self, String> {
        if flag && self.prologue.layout == DesignCanvasGeometryLayout::Legacy {
            return Err("second_boundary_flag must be false in the legacy layout".into());
        }
        self.second_boundary_flag = flag;
        Ok(self)
    }
    pub fn record_index(&self) -> u32 {
        self.record_index
    }
    fn frame_length(&self) -> u64 {
        let prefix = u64_from_index(self.prologue.layout.offsets().prefix);
        u64_from_index(self.label.encode_utf16().count())
            .checked_mul(2)
            .and_then(|len| prefix.checked_add(len))
            .unwrap_or(prefix)
    }
    fn paired_byte_offset(&self) -> u64 {
        self.byte_offset
            .checked_add(self.frame_length())
            .unwrap_or(self.byte_offset)
    }
    fn scope_reference_offset(&self) -> u64 {
        u64_from_index(self.prologue.layout.offsets().scope)
            .checked_add(1)
            .and_then(|delta| self.byte_offset.checked_add(delta))
            .unwrap_or(self.byte_offset)
    }
    fn visibility_offset(&self) -> u64 {
        u64_from_index(self.prologue.layout.offsets().first_boundary)
            .checked_sub(1)
            .and_then(|delta| self.byte_offset.checked_add(delta))
            .unwrap_or(self.byte_offset)
    }
    fn paired_component_reference_offset(&self) -> u64 {
        let base = self.paired_byte_offset();
        base.checked_add(20).unwrap_or(base)
    }
    fn boundary_coordinate_offsets(&self) -> [u64; 8] {
        let offsets = self.prologue.layout.offsets();
        let add = |base: usize, extra: usize| {
            base.checked_add(extra)
                .map(u64_from_index)
                .and_then(|delta| self.byte_offset.checked_add(delta))
                .unwrap_or(self.byte_offset)
        };
        [
            add(offsets.first_boundary, 0),
            add(offsets.first_boundary, 8),
            add(offsets.first_boundary, 16),
            add(offsets.first_boundary, 24),
            add(offsets.second_boundary, 0),
            add(offsets.second_boundary, 8),
            add(offsets.second_boundary, 16),
            add(offsets.second_boundary, 24),
        ]
    }
    fn second_boundary_flag_offset(&self) -> u64 {
        self.byte_offset
            .checked_add(u64_from_index(self.prologue.layout.offsets().state))
            .unwrap_or(self.byte_offset)
    }
    fn plane_reference_offset(&self) -> u64 {
        let marker = u64_from_index(self.prologue.layout.offsets().plane);
        let value = if self.prologue.layout == DesignCanvasGeometryLayout::ExpandedPlaneless {
            marker
        } else {
            marker.checked_add(1).unwrap_or(marker)
        };
        self.byte_offset
            .checked_add(value)
            .unwrap_or(self.byte_offset)
    }
    pub fn display_through(&self) -> Option<bool> {
        (self.prologue.layout == DesignCanvasGeometryLayout::Modern)
            .then_some(self.second_boundary_flag)
    }
    pub fn flag_assumed(&self) -> bool {
        !self.second_boundary_flag
            && !matches!(
                self.prologue.layout,
                DesignCanvasGeometryLayout::Legacy | DesignCanvasGeometryLayout::Modern
            )
    }
    fn component_reference_offset(&self) -> u64 {
        u64_from_index(self.prologue.layout.offsets().component)
            .checked_add(1)
            .and_then(|delta| self.byte_offset.checked_add(delta))
            .unwrap_or(self.byte_offset)
    }
    fn asset_reference_offset(&self) -> u64 {
        u64_from_index(self.prologue.layout.offsets().asset)
            .checked_add(1)
            .and_then(|delta| self.byte_offset.checked_add(delta))
            .unwrap_or(self.byte_offset)
    }
    fn label_offset(&self) -> u64 {
        self.byte_offset
            .checked_add(u64_from_index(self.prologue.layout.offsets().prefix))
            .unwrap_or(self.byte_offset)
    }
}

/// Canvas image-asset record with a nonempty UTF-16 name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DesignCanvasAsset {
    class_tag: DesignClassTag,
    record_index: u32,
    name: String,
}
impl DesignCanvasAsset {
    pub fn new(class_tag: DesignClassTag, record_index: u32, name: String) -> Result<Self, String> {
        if name.is_empty() {
            return Err("asset_name must be nonempty".into());
        }
        u32::try_from(name.encode_utf16().count())
            .map_err(|_| "asset_name UTF-16 count must fit u32")?;
        Ok(Self {
            class_tag,
            record_index,
            name,
        })
    }
    fn frame_length(&self) -> u64 {
        u64_from_index(self.name.encode_utf16().count())
            .checked_mul(2)
            .and_then(|len| CANVAS_IMAGE_ASSET_PREFIX_BYTES.checked_add(len))
            .unwrap_or(CANVAS_IMAGE_ASSET_PREFIX_BYTES)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DesignCanvasScopeForm {
    Compact,
    Expanded,
}
impl DesignCanvasScopeForm {
    fn reference_offset(self) -> u64 {
        match self {
            Self::Compact => 22,
            Self::Expanded => 26,
        }
    }
}

/// Exact image-plane binding owned by one Design `Canvas` scope.
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "DesignCanvasImageWire")]
pub struct DesignCanvasImage {
    /// Globally unique native binding identity.
    pub id: String,
    /// Owning Canvas scope.
    pub scope_record_index: u32,
    /// Supporting construction-plane entity.
    pub plane_entity_suffix: Option<u32>,
    /// Component entity owning the Canvas.
    pub component_entity_suffix: u32,
    geometry: DesignCanvasGeometry,
    asset: DesignCanvasAsset,
    scope_form: DesignCanvasScopeForm,
}

impl DesignCanvasImage {
    pub fn new(
        id: String,
        scope_record_index: u32,
        geometry_reference_offset: u64,
        geometry: DesignCanvasGeometry,
        asset: DesignCanvasAsset,
        plane_entity_suffix: Option<u32>,
        component_entity_suffix: u32,
    ) -> Result<Self, String> {
        if plane_entity_suffix.is_none()
            != (geometry.prologue.layout == DesignCanvasGeometryLayout::ExpandedPlaneless)
        {
            return Err("plane_entity_suffix must be null exactly in the planeless layout".into());
        }
        if geometry.record_index == asset.record_index {
            return Err("asset_record_index must differ from geometry_record_index".into());
        }
        let scope_offset = geometry
            .paired_byte_offset()
            .checked_add(geometry.prologue.layout.paired_len())
            .and_then(|offset| offset.checked_add(asset.frame_length()))
            .ok_or("asset_name must end at a representable scope byte offset")?;
        let scope_form = match geometry_reference_offset.checked_sub(scope_offset) {
            Some(22) => DesignCanvasScopeForm::Compact,
            Some(26) => DesignCanvasScopeForm::Expanded,
            _ => return Err("geometry_reference_offset must locate a compact or expanded Canvas scope reference".into()),
        };
        geometry_reference_offset
            .checked_add(4)
            .ok_or("geometry_reference_offset must leave a complete u32 reference")?;
        Ok(Self {
            id,
            scope_record_index,
            plane_entity_suffix,
            component_entity_suffix,
            geometry,
            asset,
            scope_form,
        })
    }
    pub fn geometry(&self) -> &DesignCanvasGeometry {
        &self.geometry
    }
    pub fn label(&self) -> &str {
        &self.geometry.label
    }

    pub fn asset_name(&self) -> &str {
        &self.asset.name
    }
    pub fn scope_byte_offset(&self) -> u64 {
        let base = self.asset_byte_offset();
        base.checked_add(self.asset.frame_length()).unwrap_or(base)
    }
    fn asset_byte_offset(&self) -> u64 {
        let base = self.geometry.paired_byte_offset();
        base.checked_add(self.geometry.prologue.layout.paired_len())
            .unwrap_or(base)
    }
    fn asset_name_offset(&self) -> u64 {
        let base = self.asset_byte_offset();
        base.checked_add(CANVAS_IMAGE_ASSET_PREFIX_BYTES)
            .unwrap_or(base)
    }
    fn geometry_reference_offset(&self) -> u64 {
        let base = self.scope_byte_offset();
        base.checked_add(self.scope_form.reference_offset())
            .unwrap_or(base)
    }
}

crate::wire_forms::wire_forms! {
    /// Exact image-plane binding owned by one Design `Canvas` scope.
    #[derive(Debug, Clone, PartialEq, Deserialize)]
    struct DesignCanvasImageWire;
    #[derive(Serialize)]
    struct DesignCanvasImageWireRef<'a>;
    {
        /// Globally unique deterministic identifier for this native binding.
        id: String => &'a str,
        /// Canvas scope record index.
        scope_record_index: u32,
        /// Byte offset of the marked scope reference in the geometry record.
        scope_reference_offset: u64,
        /// Dynamic class tag of the primary geometry record.
        geometry_class_tag: String => &'a str,
        /// Geometry record index.
        geometry_record_index: u32,
        /// Byte offset of the scope's marked geometry-record reference.
        geometry_reference_offset: u64,
        /// Byte offset of the primary geometry record.
        geometry_byte_offset: u64,
        /// Fixed geometry prologue immediately following the primary record header.
        geometry_prologue: NativeBytes<Vec<u8>>,
        /// Whether the Canvas raster is visible.
        visible: bool,
        /// Byte offset of the visibility byte in the geometry prologue.
        visibility_offset: u64,
        /// Byte length from the primary geometry header to its paired header.
        geometry_frame_length: u64,
        /// Dynamic class tag of the paired geometry record.
        paired_geometry_class_tag: String => &'a str,
        /// Byte offset of the paired geometry record.
        paired_geometry_byte_offset: u64,
        /// Byte offset of the paired record's marked component reference.
        paired_component_reference_offset: u64,
        /// Two opposite boundary segments in plane-local coordinates.
        boundary_segments: [[Point2; 2]; 2],
        /// Byte offsets of the eight boundary-coordinate f64 values.
        boundary_coordinate_offsets: [u64; 8],
        second_boundary_flag: bool,
        second_boundary_flag_offset: u64,
        /// Design entity suffix of the supporting construction plane.
        plane_entity_suffix: Option<u32>,
        /// Byte offset of the construction-plane reference value, or of its null marker.
        plane_reference_offset: u64,
        /// Design entity suffix of the component owning the Canvas.
        component_entity_suffix: u32,
        /// Byte offset of the marked component reference.
        component_reference_offset: u64,
        /// Dynamic class tag of the standalone image-asset record.
        asset_class_tag: String => &'a str,
        /// Image-asset record index.
        asset_record_index: u32,
        /// Byte offset of the marked image-asset reference.
        asset_reference_offset: u64,
        /// Byte offset of the image-asset record.
        asset_byte_offset: u64,
        /// Archive entry basename stored by the image-asset record.
        asset_name: String => &'a str,
        /// Byte offset of the asset name's UTF-16LE code units.
        asset_name_offset: u64,
        /// Persistent Canvas label stored after the boundary segments.
        label: String => &'a str,
        /// Byte offset of the label's UTF-16LE code units.
        label_offset: u64,
        /// Normalized raster opacity.
        opacity: f32,
        /// Image-plane origin in model-space millimeters.
        origin: Point3,
        /// Unit direction of increasing image u coordinate.
        u_axis: Vector3,
        /// Unit direction of increasing image v coordinate.
        v_axis: Vector3,
        /// Uninterpreted fixed geometry payload between the plane reference and scope link.
        geometry_payload: NativeBytes<Vec<u8>> => NativeBytes<&'a [u8]>,
    }
}

impl Serialize for DesignCanvasImage {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (opacity, frame) = self.geometry.payload.decoded();
        let geometry_payload = self.geometry.payload.bytes();
        let [geometry_class_tag, paired_geometry_class_tag] = &self.geometry.class_tags;
        DesignCanvasImageWireRef {
            id: &self.id,
            scope_record_index: self.scope_record_index,
            scope_reference_offset: self.geometry.scope_reference_offset(),
            geometry_class_tag,
            geometry_record_index: self.geometry.record_index,
            geometry_reference_offset: self.geometry_reference_offset(),
            geometry_byte_offset: self.geometry.byte_offset,
            geometry_prologue: (self.geometry.prologue.bytes()).into(),
            visible: self.geometry.prologue.visible(),
            visibility_offset: self.geometry.visibility_offset(),
            geometry_frame_length: self.geometry.frame_length(),
            paired_geometry_class_tag,
            paired_geometry_byte_offset: self.geometry.paired_byte_offset(),
            paired_component_reference_offset: self.geometry.paired_component_reference_offset(),
            boundary_segments: self.geometry.boundary.segments(),
            boundary_coordinate_offsets: self.geometry.boundary_coordinate_offsets(),
            second_boundary_flag: self.geometry.second_boundary_flag,
            second_boundary_flag_offset: self.geometry.second_boundary_flag_offset(),
            plane_entity_suffix: self.plane_entity_suffix,
            plane_reference_offset: self.geometry.plane_reference_offset(),
            component_entity_suffix: self.component_entity_suffix,
            component_reference_offset: self.geometry.component_reference_offset(),
            asset_class_tag: self.asset.class_tag.as_str(),
            asset_record_index: self.asset.record_index,
            asset_reference_offset: self.geometry.asset_reference_offset(),
            asset_byte_offset: self.asset_byte_offset(),
            asset_name: &self.asset.name,
            asset_name_offset: self.asset_name_offset(),
            label: &self.geometry.label,
            label_offset: self.geometry.label_offset(),
            opacity,
            origin: frame.origin().get(),
            u_axis: *frame.u_axis().as_raw(),
            v_axis: *frame.v_axis().as_raw(),
            geometry_payload: (&geometry_payload).into(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<DesignCanvasImageWire> for DesignCanvasImage {
    type Error = String;
    fn try_from(wire: DesignCanvasImageWire) -> Result<Self, Self::Error> {
        let label_bytes = u64_from_index(wire.label.encode_utf16().count())
            .checked_mul(2)
            .ok_or("label length overflow")?;
        let prefix = wire
            .geometry_frame_length
            .checked_sub(label_bytes)
            .ok_or("geometry_frame_length is shorter than its label")?;
        let layout = DesignCanvasGeometryLayout::from_prefix(prefix)
            .ok_or("unsupported geometry_frame_length")?;
        let geometry_prologue =
            DesignCanvasPrologue::from_layout(layout, wire.geometry_prologue.as_slice())?;
        if geometry_prologue.visible() != wire.visible {
            return Err("visible must match geometry_prologue".into());
        }
        let geometry_payload =
            DesignCanvasGeometryPayload::try_from(wire.geometry_payload.as_slice())?;
        let (opacity, frame) = geometry_payload.decoded();
        let origin = frame.origin().get();
        let u_axis = frame.u_axis();
        let v_axis = frame.v_axis();
        if wire.opacity != opacity {
            return Err("opacity must match geometry_payload".into());
        }
        for (name, declared, decoded) in [
            (
                "origin",
                [wire.origin.x, wire.origin.y, wire.origin.z],
                [origin.x, origin.y, origin.z],
            ),
            (
                "u_axis",
                [wire.u_axis.x, wire.u_axis.y, wire.u_axis.z],
                [u_axis.as_raw().x, u_axis.as_raw().y, u_axis.as_raw().z],
            ),
            (
                "v_axis",
                [wire.v_axis.x, wire.v_axis.y, wire.v_axis.z],
                [v_axis.as_raw().x, v_axis.as_raw().y, v_axis.as_raw().z],
            ),
        ] {
            if declared
                .into_iter()
                .zip(decoded)
                .any(|(left, right)| left != right)
            {
                return Err(format!("{name} must match geometry_payload"));
            }
        }
        let geometry = DesignCanvasGeometry::new(
            [wire.geometry_class_tag, wire.paired_geometry_class_tag],
            wire.geometry_record_index,
            wire.geometry_byte_offset,
            wire.label,
            geometry_prologue,
            DesignCanvasBounds::try_from(wire.boundary_segments)?,
            geometry_payload,
        )?
        .with_second_boundary_flag(wire.second_boundary_flag)?;
        let asset = DesignCanvasAsset::new(
            DesignClassTag::try_from(wire.asset_class_tag)
                .map_err(|error| format!("asset_class_tag: {error}"))?,
            wire.asset_record_index,
            wire.asset_name,
        )?;
        let image = Self::new(
            wire.id,
            wire.scope_record_index,
            wire.geometry_reference_offset,
            geometry,
            asset,
            wire.plane_entity_suffix,
            wire.component_entity_suffix,
        )?;
        for (name, declared, derived) in [
            (
                "scope_reference_offset",
                wire.scope_reference_offset,
                image.geometry.scope_reference_offset(),
            ),
            (
                "visibility_offset",
                wire.visibility_offset,
                image.geometry.visibility_offset(),
            ),
            (
                "geometry_frame_length",
                wire.geometry_frame_length,
                image.geometry.frame_length(),
            ),
            (
                "paired_geometry_byte_offset",
                wire.paired_geometry_byte_offset,
                image.geometry.paired_byte_offset(),
            ),
            (
                "paired_component_reference_offset",
                wire.paired_component_reference_offset,
                image.geometry.paired_component_reference_offset(),
            ),
            (
                "second_boundary_flag_offset",
                wire.second_boundary_flag_offset,
                image.geometry.second_boundary_flag_offset(),
            ),
            (
                "plane_reference_offset",
                wire.plane_reference_offset,
                image.geometry.plane_reference_offset(),
            ),
            (
                "component_reference_offset",
                wire.component_reference_offset,
                image.geometry.component_reference_offset(),
            ),
            (
                "asset_reference_offset",
                wire.asset_reference_offset,
                image.geometry.asset_reference_offset(),
            ),
            (
                "asset_byte_offset",
                wire.asset_byte_offset,
                image.asset_byte_offset(),
            ),
            (
                "asset_name_offset",
                wire.asset_name_offset,
                image.asset_name_offset(),
            ),
            (
                "label_offset",
                wire.label_offset,
                image.geometry.label_offset(),
            ),
        ] {
            if declared != derived {
                return Err(format!("{name} must match the Canvas record layout"));
            }
        }
        if wire.boundary_coordinate_offsets != image.geometry.boundary_coordinate_offsets() {
            return Err("boundary_coordinate_offsets must match the Canvas record layout".into());
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests;
