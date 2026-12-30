// SPDX-License-Identifier: Apache-2.0
//! JT element framing, object-type identifiers, validated value types, and
//! scene-graph/property/LOD element parsers shared across JT host codecs.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::{assemble_u32_le, assemble_u64_le};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::{FiniteBinary32, UnitBinary32};
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};

use crate::container::ByteOrder;
use crate::layout::jt_tristrip_shape_node_family_data as jt_family;
use crate::packets::{frame_int32_cdp2, ArithmeticWorkBound};

/// End-of-elements marker object-type GUID (`ff[16]`).
pub const END_OBJECT_TYPE: [u8; 16] = [0xff; 16];

/// Partition node object-type GUID (`10dd103e-2ac8-11d1-9b6b-0080c7bb5997`).
pub const PARTITION_NODE_TYPE: [u8; 16] = [
    0x3e, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Group node object-type GUID (`10dd101b-2ac8-11d1-9b6b-0080c7bb5997`).
pub const GROUP_NODE_TYPE: [u8; 16] = [
    0x1b, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Instance node object-type GUID (`10dd102a-2ac8-11d1-9b6b-0080c7bb5997`).
pub const INSTANCE_NODE_TYPE: [u8; 16] = [
    0x2a, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Part node object-type GUID (`ce357244-38fb-11d1-a506-006097bdc6e1`).
pub const PART_NODE_TYPE: [u8; 16] = [
    0x44, 0x72, 0x35, 0xce, 0xfb, 0x38, 0xd1, 0x11, 0xa5, 0x06, 0x00, 0x60, 0x97, 0xbd, 0xc6, 0xe1,
];

/// Meta-data node object-type GUID (`ce357245-38fb-11d1-a506-006097bdc6e1`).
pub const META_DATA_NODE_TYPE: [u8; 16] = [
    0x45, 0x72, 0x35, 0xce, 0xfb, 0x38, 0xd1, 0x11, 0xa5, 0x06, 0x00, 0x60, 0x97, 0xbd, 0xc6, 0xe1,
];

/// LOD node object-type GUID (`10dd102c-2ac8-11d1-9b6b-0080c7bb5997`).
pub const LOD_NODE_TYPE: [u8; 16] = [
    0x2c, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Range-LOD node object-type GUID (`10dd104c-2ac8-11d1-9b6b-0080c7bb5997`).
pub const RANGE_LOD_NODE_TYPE: [u8; 16] = [
    0x4c, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Tri-strip set shape node object-type GUID (`10dd1077-2ac8-11d1-9b6b-0080c7bb5997`).
pub const TRI_STRIP_SHAPE_NODE_TYPE: [u8; 16] = [
    0x77, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Tri-strip set shape-LOD element object-type GUID (`10dd10ab-2ac8-11d1-9b6b-0080c7bb5997`).
pub const TRI_STRIP_LOD_TYPE: [u8; 16] = [
    0xab, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Geometric transform attribute object-type GUID (`10dd1083-2ac8-11d1-9b6b-0080c7bb5997`).
pub const GEOMETRIC_TRANSFORM_TYPE: [u8; 16] = [
    0x83, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Material attribute object-type GUID (`10dd1030-2ac8-11d1-9b6b-0080c7bb5997`).
pub const MATERIAL_ATTRIBUTE_TYPE: [u8; 16] = [
    0x30, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// String property atom object-type GUID (`10dd106e-2ac8-11d1-9b6b-0080c7bb5997`).
pub const STRING_PROPERTY_ATOM_TYPE: [u8; 16] = [
    0x6e, 0x10, 0xdd, 0x10, 0xc8, 0x2a, 0xd1, 0x11, 0x9b, 0x6b, 0x00, 0x80, 0xc7, 0xbb, 0x59, 0x97,
];

/// Late-loaded property atom object-type GUID (`e0b05be5-fbbd-11d1-a3a7-00aa00d10954`).
pub const LATE_LOADED_PROPERTY_ATOM_TYPE: [u8; 16] = [
    0xe5, 0x5b, 0xb0, 0xe0, 0xbd, 0xfb, 0xd1, 0x11, 0xa3, 0xa7, 0x00, 0xaa, 0x00, 0xd1, 0x09, 0x54,
];

/// Property key naming the late-loaded shape implementation segment.
pub const SHAPE_IMPLEMENTATION_KEY: &str = "JT_LLPROP_SHAPEIMPL";

/// Standard 6-byte trailing marker after JT 9 shape-LOD and metadata element sequences.
pub const JT9_SEGMENT_TAIL: [u8; 6] = [1, 0, 0, 0, 0, 0];

/// One framed object element inside a JT segment payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedJtElement {
    /// Byte offset of `element_byte_len` relative to the payload slice.
    pub offset: usize,
    /// Exact 16-byte object-type identifier.
    pub object_type_id: [u8; 16],
    /// Serialized 32-bit object identifier.
    pub object_id: u32,
    /// Object base-type discriminator byte.
    pub object_base_type: u8,
    /// Byte range of the element body inside the payload slice.
    pub body: std::ops::Range<usize>,
}

/// Parses an end-marker-terminated little-endian JT element sequence.
///
/// Returns `(elements, end_offset)` where `end_offset` is immediately after the
/// 20-byte end-of-elements marker (`element_byte_len = 16`, `ff[16]`).
#[must_use]
pub fn parse_element_sequence(payload: &[u8]) -> Option<(Vec<ParsedJtElement>, usize)> {
    parse_element_sequence_with_order(payload, ByteOrder::Little)
}

/// Parses an end-marker-terminated JT element sequence in the specified byte order.
#[must_use]
pub fn parse_element_sequence_with_order(
    payload: &[u8],
    byte_order: ByteOrder,
) -> Option<(Vec<ParsedJtElement>, usize)> {
    let mut elements = Vec::new();
    let mut view = View::over_retained(payload);
    loop {
        let cursor = view.position();
        let element_byte_len = byte_order.read_u32(&mut view)?;
        let (_, element_view) = view.take_counted_child(u64::from(element_byte_len), 1)?;
        let element = element_view.window();
        if element_byte_len == 16 && element == END_OBJECT_TYPE {
            return Some((elements, view.position()));
        }
        let object_type_id = element.get(..16).and_then(|bytes| bytes.try_into().ok())?;
        let &object_base_type = element.get(16)?;
        let object_id = byte_order.u32_at(element, 17)?;
        if element.len() < 21 {
            return None;
        }
        let body_start = element_view.start().checked_add(21)?;
        elements.push(ParsedJtElement {
            offset: cursor,
            object_type_id,
            object_id,
            object_base_type,
            body: body_start..element_view.end(),
        });
    }
}

/// Parses a sequence of JT elements that may end either at an end-of-elements
/// marker or cleanly at the exact end of `payload` (as in JT 8 shape segments).
#[must_use]
pub fn parse_element_sequence_lenient(
    payload: &[u8],
    byte_order: ByteOrder,
) -> Option<(Vec<ParsedJtElement>, usize)> {
    let mut elements = Vec::new();
    let mut view = View::over_retained(payload);
    while !view.is_empty() {
        let cursor = view.position();
        let element_byte_len = byte_order.read_u32(&mut view)?;
        let (_, element_view) = view.take_counted_child(u64::from(element_byte_len), 1)?;
        let element = element_view.window();
        if element_byte_len == 16 && element == END_OBJECT_TYPE {
            return Some((elements, view.position()));
        }
        let object_type_id = element.get(..16).and_then(|bytes| bytes.try_into().ok())?;
        let &object_base_type = element.get(16)?;
        let object_id = byte_order.u32_at(element, 17)?;
        if element.len() < 21 {
            return None;
        }
        let body_start = element_view.start().checked_add(21)?;
        elements.push(ParsedJtElement {
            offset: cursor,
            object_type_id,
            object_id,
            object_base_type,
            body: body_start..element_view.end(),
        });
    }
    Some((elements, view.position()))
}

/// Decodes little-endian 32-bit object IDs from a packed 4-byte-aligned slice.
#[must_use]
pub fn read_object_ids(encoded: &[u8]) -> Vec<u32> {
    encoded
        .as_chunks::<4>()
        .0
        .iter()
        .map(|bytes| assemble_u32_le(*bytes))
        .collect()
}

/// Schema version paired with the extra field introduced by version 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JtVersioned<T> {
    /// Version 1 without the version-2 field.
    One,
    /// Version 2 carrying its required value.
    Two(T),
}

impl<T> JtVersioned<T> {
    /// Validates a `(version, optional_value)` wire pair.
    ///
    /// # Errors
    /// Returns `err` for any version other than 1 (without value) or 2 (with a valid value).
    pub fn from_wire<W>(
        version: u16,
        value: Option<W>,
        parse: impl FnOnce(W) -> Result<T, &'static str>,
        err: &'static str,
    ) -> Result<Self, &'static str> {
        match (version, value) {
            (1, None) => Ok(Self::One),
            (2, Some(value)) => Ok(Self::Two(parse(value)?)),
            _ => Err(err),
        }
    }

    /// Splits into `(version_number, optional_value)` for wire serialization.
    #[must_use]
    pub fn into_wire_with<W>(self, map: impl FnOnce(T) -> W) -> (u16, Option<W>) {
        match self {
            Self::One => (1, None),
            Self::Two(value) => (2, Some(map(value))),
        }
    }
}

/// Vertex-shape data version carried by a JT 9 tri-strip shape node.
pub type JtVertexVersion = JtVersioned<u64>;

impl TryFrom<(u16, Option<u64>)> for JtVertexVersion {
    type Error = &'static str;
    fn try_from((version, bindings): (u16, Option<u64>)) -> Result<Self, Self::Error> {
        Self::from_wire(
            version,
            bindings,
            Ok,
            "vertex_version/version_2_vertex_bindings: version 1 has no repeated bindings and version 2 requires them",
        )
    }
}

impl JtVertexVersion {
    /// Splits into `(version_number, optional_v2_bindings)` for wire serialization.
    #[must_use]
    pub fn into_wire(self) -> (u16, Option<u64>) {
        self.into_wire_with(|bindings| bindings)
    }
}

/// Material-attribute schema version and optional version-2 reflectivity.
pub type JtMaterialVersion = JtVersioned<UnitBinary32>;

impl TryFrom<(u16, Option<f32>)> for JtMaterialVersion {
    type Error = &'static str;
    fn try_from((version, reflectivity): (u16, Option<f32>)) -> Result<Self, Self::Error> {
        Self::from_wire(
            version,
            reflectivity,
            |value| {
                UnitBinary32::try_from(value)
                    .map_err(|_| "reflectivity: expected a finite fraction in 0..=1")
            },
            "version/reflectivity: version 1 has no reflectivity and version 2 requires a finite fraction in 0..=1",
        )
    }
}

impl JtMaterialVersion {
    /// Splits into `(version_number, optional_reflectivity)` for wire serialization.
    #[must_use]
    pub fn into_wire(self) -> (u16, Option<f32>) {
        self.into_wire_with(Into::into)
    }
}

/// Strictly increasing nonnegative eye-distance range limits for a Range-LOD node.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Vec<f32>")]
pub struct JtRangeLimits(Vec<FiniteBinary32>);

impl Serialize for JtRangeLimits {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl JtRangeLimits {
    /// Validates finite nonnegative strictly increasing range limits.
    pub fn from_finite(values: Vec<FiniteBinary32>) -> Result<Self, &'static str> {
        if values.iter().any(|value| value.get() < 0.0)
            || values.windows(2).any(|pair| pair[0].get() >= pair[1].get())
        {
            return Err("range_limits: expected finite nonnegative strictly increasing distances");
        }
        Ok(Self(values))
    }

    /// Borrows the validated range limits.
    #[must_use]
    pub fn as_slice(&self) -> &[FiniteBinary32] {
        &self.0
    }
}

impl TryFrom<Vec<f32>> for JtRangeLimits {
    type Error = &'static str;
    fn try_from(values: Vec<f32>) -> Result<Self, Self::Error> {
        let values = values
            .into_iter()
            .map(|value| {
                FiniteBinary32::new(value).ok_or(
                    "range_limits: expected finite nonnegative strictly increasing distances",
                )
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_finite(values)
    }
}

impl From<JtRangeLimits> for Vec<f32> {
    fn from(value: JtRangeLimits) -> Self {
        value.0.into_iter().map(FiniteBinary32::get).collect()
    }
}

/// Finite axis-aligned bounding box with ordered minimum and maximum XYZ corners.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JtBounds([[FiniteBinary32; 3]; 2]);

impl JtBounds {
    /// Validates that each minimum coordinate is no greater than its maximum.
    #[must_use]
    pub fn from_finite(bounds: [[FiniteBinary32; 3]; 2]) -> Option<Self> {
        bounds[0]
            .iter()
            .zip(bounds[1])
            .all(|(minimum, maximum)| minimum.get() <= maximum.get())
            .then_some(Self(bounds))
    }

    /// Returns the `[[min_x, min_y, min_z], [max_x, max_y, max_z]]` array.
    #[must_use]
    pub fn get(self) -> [[f32; 3]; 2] {
        self.0.map(|row| row.map(FiniteBinary32::get))
    }
}

impl TryFrom<[[f32; 3]; 2]> for JtBounds {
    type Error = &'static str;

    fn try_from(bounds: [[f32; 3]; 2]) -> Result<Self, Self::Error> {
        let [[x0, y0, z0], [x1, y1, z1]] = bounds;
        let finite =
            |value| FiniteBinary32::new(value).ok_or("bounds: expected finite ordered corners");
        let bounds = [
            [finite(x0)?, finite(y0)?, finite(z0)?],
            [finite(x1)?, finite(y1)?, finite(z1)?],
        ];
        Self::from_finite(bounds).ok_or("bounds: expected finite ordered corners")
    }
}

impl From<JtBounds> for [[f32; 3]; 2] {
    fn from(bounds: JtBounds) -> Self {
        bounds.get()
    }
}

/// Finite nonnegative surface area value.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JtArea(FiniteBinary32);

impl JtArea {
    /// Constructs a validated nonnegative finite area.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        FiniteBinary32::new(value)
            .filter(|_| value >= 0.0)
            .map(Self)
    }

    /// Returns the scalar area value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0.get()
    }
}

impl TryFrom<f32> for JtArea {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("area: expected finite nonnegative value")
    }
}

/// Finite specular exponent in `[1.0, 128.0]`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JtShininess(FiniteBinary32);

impl JtShininess {
    /// Constructs a validated shininess value in `[1.0, 128.0]`.
    #[must_use]
    pub fn new(value: f32) -> Option<Self> {
        FiniteBinary32::new(value)
            .filter(|_| (1.0..=128.0).contains(&value))
            .map(Self)
    }

    /// Returns the scalar shininess value.
    #[must_use]
    pub fn get(self) -> f32 {
        self.0.get()
    }
}

impl TryFrom<f32> for JtShininess {
    type Error = &'static str;

    fn try_from(value: f32) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("shininess: expected finite value in [1, 128]")
    }
}

/// Validates four RGBA components as unit fractions in `[0, 1]`.
pub fn jt_rgba_from_wire(raw: [f32; 4]) -> Result<[UnitBinary32; 4], &'static str> {
    let [r, g, b, a] = raw;
    let unit = |value| UnitBinary32::new(value).ok_or("color: expected unit fractions");
    Ok([unit(r)?, unit(g)?, unit(b)?, unit(a)?])
}

/// A finite JT affine matrix with nonzero mutually orthogonal spatial rows.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f32; 4]; 4]", into = "[[f32; 4]; 4]")]
pub struct JtTransformMatrix([[FiniteBinary32; 4]; 4]);

impl JtTransformMatrix {
    /// Validates an affine row-major 4x4 matrix with nonzero orthogonal spatial rows.
    #[must_use]
    pub fn from_finite(matrix: [[FiniteBinary32; 4]; 4]) -> Option<Self> {
        let raw = matrix.map(|row| row.map(FiniteBinary32::get));
        if raw[0][3] != 0.0 || raw[1][3] != 0.0 || raw[2][3] != 0.0 || raw[3][3] != 1.0 {
            return None;
        }
        let rows = [&raw[0][..3], &raw[1][..3], &raw[2][..3]];
        let lengths = rows.map(|row| {
            row.iter()
                .fold(0.0_f64, |length, value| length.hypot(f64::from(*value)))
        });
        if lengths
            .iter()
            .any(|length| !length.is_finite() || *length == 0.0)
        {
            return None;
        }
        for (first, second) in [(0, 1), (0, 2), (1, 2)] {
            let dot = rows[first]
                .iter()
                .zip(rows[second])
                .map(|(left, right)| f64::from(*left) * f64::from(*right))
                .sum::<f64>();
            if dot.abs() > 1.0e-5 * lengths[first] * lengths[second] {
                return None;
            }
        }
        Some(Self(matrix))
    }

    /// Returns the raw 4x4 row-major matrix entries.
    #[must_use]
    pub fn get(self) -> [[f32; 4]; 4] {
        self.0.map(|row| row.map(FiniteBinary32::get))
    }

    /// Converts this row-vector JT affine matrix to a column-vector [`Transform`].
    #[must_use]
    pub fn placement(self) -> Option<Transform> {
        let matrix = self.get().map(|row| row.map(f64::from));
        Transform::affine(std::array::from_fn(|row| {
            std::array::from_fn(|column| matrix[column][row])
        }))
    }
}

impl TryFrom<[[f32; 4]; 4]> for JtTransformMatrix {
    type Error = &'static str;

    fn try_from(raw: [[f32; 4]; 4]) -> Result<Self, Self::Error> {
        let mut matrix = [[FiniteBinary32::ZERO; 4]; 4];
        for (row, values) in raw.into_iter().enumerate() {
            for (column, value) in values.into_iter().enumerate() {
                matrix[row][column] = FiniteBinary32::new(value)
                    .ok_or("matrix: expected finite affine orthogonal rows")?;
            }
        }
        Self::from_finite(matrix).ok_or("matrix: expected finite affine orthogonal rows")
    }
}

impl From<JtTransformMatrix> for [[f32; 4]; 4] {
    fn from(matrix: JtTransformMatrix) -> Self {
        matrix.get()
    }
}

/// Parses a JT 9 or JT 10+ base-node prefix (`version`, `flags`, `attribute_ids`, `family_data`).
///
/// Below major 10, `version` is `u16 LE`; at major 10 and later, `version` is `u8`.
#[must_use]
pub fn parse_base_node_body(body: &[u8], format_major: u16) -> Option<(u16, u32, &[u8], &[u8])> {
    let (version, flags_offset, count_offset, attributes_offset): (u16, usize, usize, usize) =
        if format_major < 10 {
            (View::u16_le_at(body, 0)?, 2, 6, 10)
        } else {
            (u16::from(*body.first()?), 1, 5, 9)
        };
    let flags = View::u32_le_at(body, flags_offset)?;
    let attribute_count = View::u32_le_at(body, count_offset)?;
    let mut view = View::over_retained(body);
    view.seek(attributes_offset)?;
    let (_, attribute_object_ids) = view.take_counted(u64::from(attribute_count), 4)?;
    Some((
        version,
        flags,
        attribute_object_ids,
        body.get(view.position()..)?,
    ))
}

/// Parses a JT 8 base-node prefix (no `version` word: `flags`, `attribute_ids`, `family_data`).
#[must_use]
pub fn parse_jt8_base_node_body(body: &[u8]) -> Option<(u32, &[u8], &[u8])> {
    let flags = View::u32_le_at(body, 0)?;
    let attribute_count = View::u32_le_at(body, 4)?;
    let mut view = View::over_retained(body);
    view.seek(8)?;
    let (_, attribute_object_ids) = view.take_counted(u64::from(attribute_count), 4)?;
    Some((flags, attribute_object_ids, body.get(view.position()..)?))
}

/// Parses a JT 9 group-data prefix (`version:u16`, `child_count:u32`, `child_ids[]`, `tail`).
#[must_use]
pub fn parse_jt9_group_data(bytes: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let mut view = View::over_retained(bytes);
    let version = view.u16_le()?;
    let count = view.u32_le()?;
    let (_, children) = view.take_counted(u64::from(count), 4)?;
    Some((version, children, bytes.get(view.position()..)?))
}

/// Parses a JT 8 group-data prefix (no version word: `child_count:u32`, `child_ids[]`, `tail`).
#[must_use]
pub fn parse_jt8_group_data(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let mut view = View::over_retained(bytes);
    let count = view.u32_le()?;
    let (_, children) = view.take_counted(u64::from(count), 4)?;
    Some((children, bytes.get(view.position()..)?))
}

/// Parses a JT 10 group-data prefix (`version:u8`, `child_count:u32`, `child_ids[]`, `tail`).
#[must_use]
pub fn parse_jt10_group_data(bytes: &[u8]) -> Option<(u8, &[u8], &[u8])> {
    let mut view = View::over_retained(bytes);
    let version = view.u8()?;
    let count = view.u32_le()?;
    let (_, children) = view.take_counted(u64::from(count), 4)?;
    Some((version, children, bytes.get(view.position()..)?))
}

/// Parses a JT 9 group-derived node body.
#[must_use]
pub fn parse_jt9_group_node_body(body: &[u8]) -> Option<(u16, &[u8], &[u8])> {
    let (_, _, _, family) = parse_base_node_body(body, 9)?;
    parse_jt9_group_data(family)
}

/// Parses a JT 9 instance-node body (`version == 1`, `child_object_id`).
#[must_use]
pub fn parse_jt9_instance_node_body(body: &[u8]) -> Option<(u16, u32)> {
    let (_, _, _, family) = parse_base_node_body(body, 9)?;
    let version = View::u16_le_at(family, 0)?;
    let child_object_id = View::u32_le_at(family, 2)?;
    (version == 1 && family.len() == 6).then_some((version, child_object_id))
}

/// Parses a JT 8 instance-node body (`child_object_id`).
#[must_use]
pub fn parse_jt8_instance_node_body(body: &[u8]) -> Option<u32> {
    let (_, _, family) = parse_jt8_base_node_body(body)?;
    let child_object_id = View::u32_le_at(family, 0)?;
    (family.len() == 4).then_some(child_object_id)
}

/// Parses a JT 10 instance-node body (`version:u8`, `child_object_id`).
#[must_use]
pub fn parse_jt10_instance_node_body(body: &[u8]) -> Option<(u8, u32)> {
    let (_, _, _, family) = parse_base_node_body(body, 10)?;
    let &version = family.first()?;
    let child_object_id = View::u32_le_at(family, 1)?;
    (family.len() == 5).then_some((version, child_object_id))
}

/// Parsed JT 9 tri-strip shape node family data.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedJtTriStripShapeNode {
    /// Reserved model-coordinate bounds.
    pub reserved_bounds: JtBounds,
    /// Untransformed model-coordinate bounds.
    pub untransformed_bounds: JtBounds,
    /// Surface area in normalized coordinate space.
    pub area: JtArea,
    /// Minimum and maximum vertex counts.
    pub vertex_count_range: [i32; 2],
    /// Minimum and maximum scene-node counts.
    pub node_count_range: [i32; 2],
    /// Minimum and maximum polygon counts.
    pub polygon_count_range: [i32; 2],
    /// Expected in-memory byte size of the late-loaded LOD.
    pub memory_byte_len: u32,
    /// Qualitative compression level in `[0, 1]`.
    pub compression_level: UnitBinary32,
    /// Vertex-shape data version (1 or 2).
    pub vertex_version: JtVertexVersion,
    /// Packed vertex-channel binding mask.
    pub vertex_bindings: u64,
    /// Quantization bits per vertex coordinate component.
    pub vertex_quantization_bits: u8,
    /// Normal quantization factor.
    pub normal_quantization_factor: u8,
    /// Quantization bits per texture-coordinate component.
    pub texture_quantization_bits: u8,
    /// Quantization bits per color component.
    pub color_quantization_bits: u8,
}

/// Parses a JT 9 tri-strip shape node body.
#[must_use]
pub fn parse_jt9_tri_strip_shape_node_body(body: &[u8]) -> Option<ParsedJtTriStripShapeNode> {
    let (_, _, _, family) = parse_base_node_body(body, 9)?;
    if family.len() < jt_family::LEN || View::u16_le_at(family, jt_family::SHAPE_VERSION)? != 1 {
        return None;
    }
    let bounds_at = |offset: usize| {
        let mut view = View::over_retained(family);
        view.seek(offset)?;
        let f = |view: &mut View<'_>| FiniteBinary32::new(view.f32_le()?);
        let bounds = [
            [f(&mut view)?, f(&mut view)?, f(&mut view)?],
            [f(&mut view)?, f(&mut view)?, f(&mut view)?],
        ];
        JtBounds::from_finite(bounds)
    };
    let range_at = |offset: usize| {
        let mut view = View::over_retained(family);
        view.seek(offset)?;
        let range = [view.i32_le()?, view.i32_le()?];
        (range[0] >= 0 && range[0] <= range[1]).then_some(range)
    };
    let compression_level =
        UnitBinary32::try_from(View::f32_le_at(family, jt_family::COMPRESSION_LEVEL)?).ok()?;
    let area = JtArea::new(View::f32_le_at(family, jt_family::AREA)?)?;
    let vertex_version = View::u16_le_at(family, jt_family::VERTEX_VERSION)?;
    if !matches!(vertex_version, 1 | 2) {
        return None;
    }
    let expected_len = if vertex_version == 1 {
        jt_family::LEN
    } else {
        108
    };
    if family.len() != expected_len {
        return None;
    }
    let vertex_bindings = View::u64_le_at(family, jt_family::VERTEX_BINDINGS)?;
    let vertex_quantization_bits = family[jt_family::VERTEX_QUANTIZATION_BITS];
    let normal_quantization_factor = family[jt_family::NORMAL_QUANTIZATION_FACTOR];
    let texture_quantization_bits = family[jt_family::TEXTURE_QUANTIZATION_BITS];
    let color_quantization_bits = family[jt_family::COLOR_QUANTIZATION_BITS];
    let vertex_version = match vertex_version {
        1 => JtVertexVersion::One,
        2 => JtVertexVersion::Two(assemble_u64_le(
            View::over_retained(family.get(jt_family::LEN..)?).array::<8>()?,
        )),
        _ => return None,
    };
    if vertex_quantization_bits > 24
        || normal_quantization_factor > 13
        || texture_quantization_bits > 24
        || color_quantization_bits > 24
    {
        return None;
    }
    Some(ParsedJtTriStripShapeNode {
        reserved_bounds: bounds_at(jt_family::RESERVED_BOUNDS)?,
        untransformed_bounds: bounds_at(jt_family::UNTRANSFORMED_BOUNDS)?,
        area,
        vertex_count_range: range_at(jt_family::VERTEX_COUNT_RANGE)?,
        node_count_range: range_at(jt_family::NODE_COUNT_RANGE)?,
        polygon_count_range: range_at(jt_family::POLYGON_COUNT_RANGE)?,
        memory_byte_len: View::u32_le_at(family, jt_family::MEMORY_BYTE_LEN)?,
        compression_level,
        vertex_version,
        vertex_bindings,
        vertex_quantization_bits,
        normal_quantization_factor,
        texture_quantization_bits,
        color_quantization_bits,
    })
}

/// Axis-aligned bounding box stored on a JT partition node.
///
/// Partition nodes without geometry may store an uninitialized empty-box
/// sentinel `[+s, +s, +s, -s, -s, -s]` where `s` is `f32::MAX` or `3.4e38_f32`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JtPartitionBox {
    /// Ordered finite bounding box (`min <= max` on every axis).
    Bounds(JtBounds),
    /// Uninitialized empty-box sentinel preserving its positive bound magnitude `s`.
    Empty(FiniteBinary32),
}

impl JtPartitionBox {
    /// Returns the raw `[[min_x, min_y, min_z], [max_x, max_y, max_z]]` array.
    #[must_use]
    pub fn get(self) -> [[f32; 3]; 2] {
        match self {
            Self::Bounds(bounds) => bounds.get(),
            Self::Empty(sentinel) => {
                let s = sentinel.get();
                [[s, s, s], [-s, -s, -s]]
            }
        }
    }

    /// Returns the ordered bounds when present, or `None` for an empty-box sentinel.
    #[must_use]
    pub const fn bounds(self) -> Option<JtBounds> {
        match self {
            Self::Bounds(bounds) => Some(bounds),
            Self::Empty(_) => None,
        }
    }

    fn from_finite(bounds: [[FiniteBinary32; 3]; 2]) -> Option<Self> {
        const F32_MAX_SENTINEL_BITS: u32 = f32::MAX.to_bits();
        const ALT_SENTINEL_BITS: u32 = 3.4e38_f32.to_bits();
        if let Some(ordered) = JtBounds::from_finite(bounds) {
            return Some(Self::Bounds(ordered));
        }
        let min = bounds[0].map(|value| value.get().to_bits());
        let max = bounds[1].map(|value| value.get().to_bits());
        let sentinel_bits = min[0];
        let is_empty = (sentinel_bits == F32_MAX_SENTINEL_BITS
            || sentinel_bits == ALT_SENTINEL_BITS)
            && min[1] == sentinel_bits
            && min[2] == sentinel_bits
            && max[0] == (sentinel_bits | 0x8000_0000)
            && max[1] == (sentinel_bits | 0x8000_0000)
            && max[2] == (sentinel_bits | 0x8000_0000);
        is_empty.then_some(Self::Empty(bounds[0][0]))
    }
}

impl TryFrom<[[f32; 3]; 2]> for JtPartitionBox {
    type Error = &'static str;

    fn try_from(bounds: [[f32; 3]; 2]) -> Result<Self, Self::Error> {
        let [[x0, y0, z0], [x1, y1, z1]] = bounds;
        let finite = |value| {
            FiniteBinary32::new(value)
                .ok_or("partition bounds: expected finite ordered corners or empty-box sentinel")
        };
        let bounds = [
            [finite(x0)?, finite(y0)?, finite(z0)?],
            [finite(x1)?, finite(y1)?, finite(z1)?],
        ];
        Self::from_finite(bounds)
            .ok_or("partition bounds: expected finite ordered corners or empty-box sentinel")
    }
}

impl From<JtPartitionBox> for [[f32; 3]; 2] {
    fn from(value: JtPartitionBox) -> Self {
        value.get()
    }
}

/// Optional secondary bounding box carried by a JT partition node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum JtPartitionBounds {
    /// Partition flag bit 0 is clear: reserved bounds precede transformed bounds.
    Reserved(JtPartitionBox),
    /// Partition flag bit 0 is set: untransformed bounds follow the count ranges.
    Untransformed(JtPartitionBox),
}

/// Parsed JT partition node linking an LSG branch to a partition file.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedJtPartitionNode {
    /// Group-node data version (`0` for JT 8).
    pub group_version: u16,
    /// Ordered child node object identifiers.
    pub child_object_ids: Vec<u32>,
    /// Decoded partition filename.
    pub file_name: String,
    /// Transformed axis-aligned bounding box (or empty-box sentinel).
    pub transformed_bounds: JtPartitionBox,
    /// Total descendant surface area in normalized coordinate space.
    pub area: JtArea,
    /// Minimum and maximum descendant vertex counts.
    pub vertex_count_range: [i32; 2],
    /// Minimum and maximum descendant node counts.
    pub node_count_range: [i32; 2],
    /// Minimum and maximum descendant polygon counts.
    pub polygon_count_range: [i32; 2],
    /// Extra bounds selected by partition flag bit 0.
    pub bounds: JtPartitionBounds,
}

fn parse_partition_tail(
    _ctx: &DecodeContext<'_>,
    group_version: u16,
    child_object_ids: Vec<u32>,
    family: &[u8],
) -> Result<Option<ParsedJtPartitionNode>, CodecError> {
    let parsed = (|| {
        let mut view = View::over_retained(family);
        let partition_flags = view.u32_le()?;
        if partition_flags & !1 != 0 {
            return None;
        }
        let name_count_raw = view.u32_le()?;
        let (name_count, name_bytes) = view.take_counted(u64::from(name_count_raw), 2)?;
        let file_name = match cadmpeg_core::decode::utf16le_text(name_bytes, name_count, false) {
            Ok(value) => value,
            Err(CodecError::Malformed(_)) => return None,
            Err(error) => return Some(Err(error)),
        };
        if file_name.is_empty() || file_name.chars().any(char::is_control) {
            return None;
        }
        let name_end = view.position();
        let bounds_at = |offset: usize| {
            let mut view = View::over_retained(family);
            view.seek(offset)?;
            let f = |view: &mut View<'_>| FiniteBinary32::new(view.f32_le()?);
            let bounds = [
                [f(&mut view)?, f(&mut view)?, f(&mut view)?],
                [f(&mut view)?, f(&mut view)?, f(&mut view)?],
            ];
            JtPartitionBox::from_finite(bounds)
        };
        let first_bounds = bounds_at(name_end)?;
        let mut cursor = name_end.checked_add(24)?;
        let transformed_bounds = if partition_flags & 1 == 0 {
            let transformed = bounds_at(cursor)?;
            cursor = cursor.checked_add(24)?;
            transformed
        } else {
            first_bounds
        };
        let area = JtArea::new(View::f32_le_at(family, cursor)?)?;
        cursor = cursor.checked_add(4)?;
        let count_range = |offset: usize| {
            let mut view = View::over_retained(family);
            view.seek(offset)?;
            let minimum = view.i32_le()?;
            let maximum = view.i32_le()?;
            (minimum >= 0 && (maximum == -1 || maximum >= minimum)).then_some([minimum, maximum])
        };
        let vertex_count_range = count_range(cursor)?;
        cursor = cursor.checked_add(8)?;
        let node_count_range = count_range(cursor)?;
        cursor = cursor.checked_add(8)?;
        let polygon_count_range = count_range(cursor)?;
        cursor = cursor.checked_add(8)?;
        let bounds = if partition_flags & 1 != 0 {
            let bounds = bounds_at(cursor)?;
            cursor = cursor.checked_add(24)?;
            JtPartitionBounds::Untransformed(bounds)
        } else {
            JtPartitionBounds::Reserved(first_bounds)
        };
        (cursor == family.len()).then_some(Ok(ParsedJtPartitionNode {
            group_version,
            child_object_ids,
            file_name,
            transformed_bounds,
            area,
            vertex_count_range,
            node_count_range,
            polygon_count_range,
            bounds,
        }))
    })();
    parsed.transpose()
}

/// Parses a JT 9 partition node body.
pub fn parse_jt9_partition_node_body(
    ctx: &DecodeContext<'_>,
    body: &[u8],
) -> Result<Option<ParsedJtPartitionNode>, CodecError> {
    let Some((_, _, _, family)) = parse_base_node_body(body, 9) else {
        return Ok(None);
    };
    let Some((group_version, child_bytes, family)) = parse_jt9_group_data(family) else {
        return Ok(None);
    };
    parse_partition_tail(ctx, group_version, read_object_ids(child_bytes), family)
}

/// Parses a JT 8 partition node body (no per-class version words).
pub fn parse_jt8_partition_node_body(
    ctx: &DecodeContext<'_>,
    body: &[u8],
) -> Result<Option<ParsedJtPartitionNode>, CodecError> {
    let Some((_, _, family)) = parse_jt8_base_node_body(body) else {
        return Ok(None);
    };
    let Some((child_bytes, family)) = parse_jt8_group_data(family) else {
        return Ok(None);
    };
    parse_partition_tail(ctx, 0, read_object_ids(child_bytes), family)
}

/// Parsed JT range-LOD node selecting among ordered alternate representations.
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedJtRangeLodNode {
    /// Group-node data version.
    pub group_version: u16,
    /// Ordered alternate-representation child object identifiers.
    pub child_object_ids: Vec<u32>,
    /// LOD-node data version.
    pub lod_version: u16,
    /// Reserved finite floating-point vector.
    pub reserved_values: Vec<FiniteBinary32>,
    /// Reserved signed integer.
    pub reserved_value: i32,
    /// Range-LOD data version.
    pub range_version: u16,
    /// Strictly increasing nonnegative eye-distance limits.
    pub range_limits: JtRangeLimits,
    /// Model-coordinate centre for range selection.
    pub center: [FiniteBinary32; 3],
}

fn parse_jt_f32_vector(view: &mut View<'_>) -> Option<Vec<FiniteBinary32>> {
    let count = view.u32_le()?;
    let count = view.counted(u64::from(count), 4)?.get();
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(FiniteBinary32::new(view.f32_le()?)?);
    }
    Some(values)
}

/// Parses a JT 9 range-LOD node body.
#[must_use]
pub fn parse_jt9_range_lod_node_body(body: &[u8]) -> Option<ParsedJtRangeLodNode> {
    let (_, _, _, family) = parse_base_node_body(body, 9)?;
    let (group_version, child_bytes, family) = parse_jt9_group_data(family)?;
    let child_object_ids = read_object_ids(child_bytes);
    let mut view = View::over_retained(family);
    let lod_version = view.u16_le()?;
    let reserved_values = parse_jt_f32_vector(&mut view)?;
    let reserved_value = view.i32_le()?;
    let range_version = view.u16_le()?;
    let range_limits = parse_jt_f32_vector(&mut view)?;
    let range_limits = JtRangeLimits::from_finite(range_limits).ok()?;
    let center = [
        FiniteBinary32::new(view.f32_le()?)?,
        FiniteBinary32::new(view.f32_le()?)?,
        FiniteBinary32::new(view.f32_le()?)?,
    ];
    if !view.is_empty() {
        return None;
    }
    Some(ParsedJtRangeLodNode {
        group_version,
        child_object_ids,
        lod_version,
        reserved_values,
        reserved_value,
        range_version,
        range_limits,
        center,
    })
}

fn decode_sparse_transform_matrix(
    view: &mut View<'_>,
    stored_values_mask: u16,
) -> Option<JtTransformMatrix> {
    let mut matrix = [
        [
            FiniteBinary32::ONE,
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
        ],
        [
            FiniteBinary32::ZERO,
            FiniteBinary32::ONE,
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
        ],
        [
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
            FiniteBinary32::ONE,
            FiniteBinary32::ZERO,
        ],
        [
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
            FiniteBinary32::ZERO,
            FiniteBinary32::ONE,
        ],
    ];
    for index in 0..16 {
        if stored_values_mask & (0x8000 >> index) == 0 {
            continue;
        }
        let value = FiniteBinary32::new(view.f32_le()?)?;
        matrix[index / 4][index % 4] = value;
    }
    if !view.is_empty() {
        return None;
    }
    JtTransformMatrix::from_finite(matrix)
}

/// Parses a JT 9 geometric-transform attribute body.
#[must_use]
pub fn parse_jt9_geometric_transform_body(
    body: &[u8],
) -> Option<(u8, u32, u16, JtTransformMatrix)> {
    let mut view = View::over_retained(body);
    let base_version = view.u16_le()?;
    let state_flags = view.u8()?;
    let field_inhibit_flags = view.u32_le()?;
    let version = view.u16_le()?;
    let stored_values_mask = view.u16_le()?;
    if base_version != 1 || version != 1 || state_flags & !0x0f != 0 || field_inhibit_flags != 0 {
        return None;
    }
    let matrix = decode_sparse_transform_matrix(&mut view, stored_values_mask)?;
    Some((state_flags, field_inhibit_flags, stored_values_mask, matrix))
}

/// Parses a JT 8 geometric-transform attribute body (no per-class version words).
#[must_use]
pub fn parse_jt8_geometric_transform_body(
    body: &[u8],
) -> Option<(u8, u32, u16, JtTransformMatrix)> {
    let mut view = View::over_retained(body);
    let state_flags = view.u8()?;
    let field_inhibit_flags = view.u32_le()?;
    let stored_values_mask = view.u16_le()?;
    if state_flags & !0x0f != 0 || field_inhibit_flags != 0 {
        return None;
    }
    let matrix = decode_sparse_transform_matrix(&mut view, stored_values_mask)?;
    Some((state_flags, field_inhibit_flags, stored_values_mask, matrix))
}

/// Parsed fields of a JT 9 material attribute.
pub type ParsedJt9Material = (
    u8,
    u32,
    JtMaterialVersion,
    u16,
    [[UnitBinary32; 4]; 4],
    JtShininess,
);

/// Parses a JT 9 material attribute body (versions 1 and 2).
#[must_use]
pub fn parse_jt9_material_body(body: &[u8]) -> Option<ParsedJt9Material> {
    let base_version = View::u16_le_at(body, 0)?;
    let state_flags = *body.get(2)?;
    let field_inhibit_flags = View::u32_le_at(body, 3)?;
    let version = View::u16_le_at(body, 7)?;
    let data_flags = View::u16_le_at(body, 9)?;
    let expected_len = match version {
        1 => 79,
        2 => 83,
        _ => return None,
    };
    let source_blend_factor = (data_flags >> 6) & 0x1f;
    let destination_blend_factor = (data_flags >> 11) & 0x1f;
    if base_version != 1
        || state_flags & !0x0f != 0
        || field_inhibit_flags & !0x01ff != 0
        || data_flags & 0x000f != 0
        || source_blend_factor > 10
        || destination_blend_factor > 10
        || body.len() != expected_len
    {
        return None;
    }
    let rgba = |offset: usize| {
        let mut view = View::over_retained(body);
        view.seek(offset)?;
        let scalar = |view: &mut View<'_>| UnitBinary32::new(view.f32_le()?);
        Some([
            scalar(&mut view)?,
            scalar(&mut view)?,
            scalar(&mut view)?,
            scalar(&mut view)?,
        ])
    };
    let colors = [rgba(11)?, rgba(27)?, rgba(43)?, rgba(59)?];
    let shininess = JtShininess::new(View::f32_le_at(body, 75)?)?;
    let reflectivity = if version == 2 {
        Some(UnitBinary32::try_from(View::f32_le_at(body, 79)?).ok()?)
    } else {
        None
    };
    let version = match (version, reflectivity) {
        (1, None) => JtMaterialVersion::One,
        (2, Some(value)) => JtMaterialVersion::Two(value),
        _ => return None,
    };
    Some((
        state_flags,
        field_inhibit_flags,
        version,
        data_flags,
        colors,
        shininess,
    ))
}

/// Parses a JT 8 material attribute body (no per-class version words; compact color flags supported).
#[must_use]
pub fn parse_jt8_material_body(body: &[u8]) -> Option<ParsedJt9Material> {
    let mut view = View::over_retained(body);
    let state_flags = view.u8()?;
    let field_inhibit_flags = view.u32_le()?;
    let data_flags = view.u16_le()?;
    if state_flags & !0x0f != 0 || field_inhibit_flags & !0x01ff != 0 {
        return None;
    }
    let read_color = |view: &mut View<'_>, compact: bool| -> Option<[UnitBinary32; 4]> {
        if compact {
            let v = UnitBinary32::new(view.f32_le()?)?;
            Some([v, v, v, UnitBinary32::new(1.0)?])
        } else {
            Some([
                UnitBinary32::new(view.f32_le()?)?,
                UnitBinary32::new(view.f32_le()?)?,
                UnitBinary32::new(view.f32_le()?)?,
                UnitBinary32::new(view.f32_le()?)?,
            ])
        }
    };
    // ISO 14306 Material Attribute Element `data_flags` compact-RGB bits:
    // bit 1 (0x0002) = Ambient common RGB (1 float instead of 4),
    // bit 2 (0x0004) = Emission common RGB (1 float instead of 4),
    // bit 3 (0x0008) = Specular common RGB (1 float instead of 4).
    // Diffuse is always 4 RGBA floats.
    let ambient = read_color(&mut view, data_flags & 0x02 != 0)?;
    let diffuse = read_color(&mut view, false)?;
    let specular = read_color(&mut view, data_flags & 0x08 != 0)?;
    let emission = read_color(&mut view, data_flags & 0x04 != 0)?;
    let shininess = JtShininess::new(view.f32_le()?)?;
    if !view.is_empty() {
        return None;
    }
    Some((
        state_flags,
        field_inhibit_flags,
        JtMaterialVersion::One,
        data_flags,
        [ambient, diffuse, specular, emission],
        shininess,
    ))
}

/// Parses a JT 9 string property atom body (`01 00 00 00 00 40 01 00`, `count:u32`, UTF-16LE).
pub fn parse_jt9_string_property_atom_body(
    _ctx: &DecodeContext<'_>,
    body: &[u8],
) -> Result<Option<String>, CodecError> {
    const PREFIX: [u8; 8] = [1, 0, 0, 0, 0, 0x40, 1, 0];
    if body.get(..8) != Some(PREFIX.as_slice()) {
        return Ok(None);
    }
    let mut view = View::over_retained(body);
    if view.seek(8).is_none() {
        return Ok(None);
    }
    let Some(count_u32) = view.u32_le() else {
        return Ok(None);
    };
    let Some((count, raw)) = view.take_counted(u64::from(count_u32), 2) else {
        return Ok(None);
    };
    if !view.is_empty() {
        return Ok(None);
    }
    match cadmpeg_core::decode::utf16le_text(raw, count, false) {
        Ok(value) => Ok(Some(value)),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Parses a JT 8 string property atom body (`state_flags:u32`, `count:u32`, UTF-16LE).
pub fn parse_jt8_string_property_atom_body(
    _ctx: &DecodeContext<'_>,
    body: &[u8],
) -> Result<Option<String>, CodecError> {
    let mut view = View::over_retained(body);
    if view.u32_le().is_none() {
        return Ok(None);
    }
    let Some(count_u32) = view.u32_le() else {
        return Ok(None);
    };
    let Some((count, raw)) = view.take_counted(u64::from(count_u32), 2) else {
        return Ok(None);
    };
    if !view.is_empty() {
        return Ok(None);
    }
    match cadmpeg_core::decode::utf16le_text(raw, count, false) {
        Ok(value) => Ok(Some(value)),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Parses a JT 9 or JT 10 string property atom body (tolerant of general `state_flags`).
pub fn parse_jt_string_property_atom_any_flags(
    ctx: &DecodeContext<'_>,
    body: &[u8],
    format_major: u16,
) -> Result<Option<String>, CodecError> {
    if format_major < 9 {
        return parse_jt8_string_property_atom_body(ctx, body);
    }
    let mut view = View::over_retained(body);
    if format_major == 9 {
        let Some(base_ver) = view.u16_le() else {
            return Ok(None);
        };
        if base_ver != 1 || view.u32_le().is_none() {
            return Ok(None);
        }
        let Some(prop_ver) = view.u16_le() else {
            return Ok(None);
        };
        if prop_ver != 1 {
            return Ok(None);
        }
    } else {
        let Some(base_ver) = view.u8() else {
            return Ok(None);
        };
        if base_ver != 1 || view.u32_le().is_none() {
            return Ok(None);
        }
        let Some(prop_ver) = view.u8() else {
            return Ok(None);
        };
        if prop_ver != 1 {
            return Ok(None);
        }
    }
    let Some(count_u32) = view.u32_le() else {
        return Ok(None);
    };
    let Some((count, raw)) = view.take_counted(u64::from(count_u32), 2) else {
        return Ok(None);
    };
    if !view.is_empty() {
        return Ok(None);
    }
    match cadmpeg_core::decode::utf16le_text(raw, count, false) {
        Ok(value) => Ok(Some(value)),
        Err(CodecError::Malformed(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// Parsed fields of a JT late-loaded property atom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedLateLoadedProperty {
    /// Base property atom state flags.
    pub state_flags: u32,
    /// Late-loaded property atom version (`0` for JT 8).
    pub property_version: u16,
    /// Target 16-byte segment identifier.
    pub segment_id: [u8; 16],
    /// Target numeric segment type.
    pub segment_type: u32,
    /// Target object identifier inside the referenced segment.
    pub payload_object_id: u32,
    /// Trailing positive reserved field.
    pub reserved_value: u32,
}

/// Parses a JT 9 late-loaded property atom body.
#[must_use]
pub fn parse_jt9_late_loaded_property_atom_body(body: &[u8]) -> Option<ParsedLateLoadedProperty> {
    if body.len() != 36 || View::u16_le_at(body, 0) != Some(1) {
        return None;
    }
    let state_flags = View::u32_le_at(body, 2)?;
    let property_version = View::u16_le_at(body, 6)?;
    let segment_id = <[u8; 16]>::try_from(&body[8..24]).ok()?;
    let segment_type = View::u32_le_at(body, 24)?;
    let payload_object_id = View::u32_le_at(body, 28)?;
    let reserved_value = View::u32_le_at(body, 32).filter(|value| *value != 0)?;
    Some(ParsedLateLoadedProperty {
        state_flags,
        property_version,
        segment_id,
        segment_type,
        payload_object_id,
        reserved_value,
    })
}

/// Parses a JT 8 late-loaded property atom body (no per-class version words).
#[must_use]
pub fn parse_jt8_late_loaded_property_atom_body(body: &[u8]) -> Option<ParsedLateLoadedProperty> {
    if body.len() < 28 {
        return None;
    }
    let state_flags = View::u32_le_at(body, 0)?;
    let segment_id = <[u8; 16]>::try_from(&body[4..20]).ok()?;
    let segment_type = View::u32_le_at(body, 20)?;
    let payload_object_id = View::u32_le_at(body, 24)?;
    let reserved_value = if body.len() == 32 {
        View::u32_le_at(body, 28)?
    } else if body.len() == 28 {
        0
    } else {
        return None;
    };
    Some(ParsedLateLoadedProperty {
        state_flags,
        property_version: 0,
        segment_id,
        segment_type,
        payload_object_id,
        reserved_value,
    })
}

/// One element's key/value property pairs in an LSG property table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPropertyTableEntry {
    /// Object identifier of the owning LSG element.
    pub element_object_id: u32,
    /// Ordered `(key_object_id, value_object_id)` pairs.
    pub pairs: Vec<(u32, u32)>,
}

/// Parsed LSG property table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedPropertyTable {
    /// Serialized property-table version.
    pub table_version: u16,
    /// Ordered per-element property entries.
    pub entries: Vec<ParsedPropertyTableEntry>,
}

/// Parses an LSG property table from `bytes`, verifying exact consumption.
pub fn parse_property_table(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
) -> Result<Option<ParsedPropertyTable>, CodecError> {
    let mut table_view = View::over_retained(bytes);
    let Some(table_version) = table_view.u16_le() else {
        return Ok(None);
    };
    let Some(table_count) = table_view.u32_le() else {
        return Ok(None);
    };
    let Some(counted) = table_view.counted(u64::from(table_count), 8) else {
        return Ok(None);
    };
    let mut entries = Vec::with_capacity(counted.get());
    for _ in 0..counted.get() {
        let Some(element_object_id) = table_view.u32_le() else {
            return Ok(None);
        };
        let mut pairs = Vec::new();
        loop {
            let Some(key_object_id) = table_view.u32_le() else {
                return Ok(None);
            };
            if key_object_id == 0 {
                break;
            }
            let Some(value_object_id) = table_view.u32_le() else {
                return Ok(None);
            };
            ctx.charge_entities(1, "parse JT property table pair")?;
            pairs.push((key_object_id, value_object_id));
        }
        entries.push(ParsedPropertyTableEntry {
            element_object_id,
            pairs,
        });
    }
    if !table_view.is_empty() {
        return Ok(None);
    }
    Ok(Some(ParsedPropertyTable {
        table_version,
        entries,
    }))
}

/// Parsed header of a JT 9 tri-strip shape-LOD element body:
/// `(vertex_bindings, topological_mesh_version, vertex_records_object_id, compressed_lod_version, compressed_representation)`.
pub type Jt9TriStripLodHeader<'a> = (u64, u16, u32, u16, &'a [u8]);

/// Parses the 20-byte fixed header of a JT 9 tri-strip shape-LOD element body.
#[must_use]
pub fn parse_jt9_tri_strip_lod_header(body: &[u8]) -> Option<Jt9TriStripLodHeader<'_>> {
    let mut view = View::over_retained(body);
    let base_version = view.u16_le()?;
    let vertex_version = view.u16_le()?;
    let vertex_bindings = view.u64_le()?;
    let topological_mesh_version = view.u16_le()?;
    let vertex_records_object_id = view.u32_le()?;
    let compressed_lod_version = view.u16_le()?;
    if base_version != 1 || vertex_version != 1 || !matches!(topological_mesh_version, 1 | 2) {
        return None;
    }
    if !matches!(compressed_lod_version, 1 | 2) {
        return None;
    }
    Some((
        vertex_bindings,
        topological_mesh_version,
        vertex_records_object_id,
        compressed_lod_version,
        body.get(view.position()..)?,
    ))
}

/// Framed `Int32CDP2` summary `(value_count, codec, byte_len)`.
pub type PacketFrame = (u32, u8, usize);

/// Number of fixed prefix topology packets before high-degree attribute-mask lanes.
pub const PREFIX_PACKET_COUNT: usize = 21;
/// Number of trailing split-face topology packets after high-degree attribute-mask lanes.
pub const SPLIT_PACKET_COUNT: usize = 2;
const LAST_PREFIX_PACKET: usize = PREFIX_PACKET_COUNT - 1;

struct PacketChain<'a> {
    representation: &'a [u8],
    frames: Vec<PacketFrame>,
    ends: Vec<usize>,
    broken: bool,
}

impl<'a> PacketChain<'a> {
    fn new(representation: &'a [u8]) -> Self {
        Self {
            representation,
            frames: Vec::new(),
            ends: Vec::new(),
            broken: false,
        }
    }

    fn end_of(
        &mut self,
        ctx: &DecodeContext<'_>,
        work_bound: &ArithmeticWorkBound,
        index: usize,
    ) -> Result<Option<usize>, CodecError> {
        while self.ends.len() <= index && !self.broken {
            let start = self.ends.last().copied().unwrap_or(0);
            let frame = match self.representation.get(start..) {
                Some(bytes) => frame_int32_cdp2(ctx, work_bound, bytes)?,
                None => None,
            };
            match frame.and_then(|frame| Some((frame, start.checked_add(frame.2)?))) {
                Some((frame, end)) => {
                    self.frames.push(frame);
                    self.ends.push(end);
                }
                None => self.broken = true,
            }
        }
        Ok(self.ends.get(index).copied())
    }
}

/// Frames a raw JT counted `u32` vector (`count:u32 LE, words[count]:u32 LE`).
#[must_use]
pub fn frame_raw_u32_vec(bytes: &[u8]) -> Option<PacketFrame> {
    let mut view = View::over_retained(bytes);
    let count = view.u32_le()?;
    let (_, payload) = view.take_counted(u64::from(count), 4)?;
    Some((count, 0, payload.len().checked_add(4)?))
}

/// Decodes a raw JT counted `u32` vector (`count:u32 LE, words[count]:u32 LE`)
/// as wrapping two's-complement `i32` words for topology mask lanes.
#[must_use]
pub fn decode_raw_u32_vec(bytes: &[u8]) -> Option<(Vec<i32>, usize)> {
    let (count, _, byte_len) = frame_raw_u32_vec(bytes)?;
    let words = bytes
        .get(4..byte_len)?
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| assemble_u32_le(*chunk).cast_signed())
        .collect::<Vec<_>>();
    (words.len() == cadmpeg_core::decode::index_from_u32(count)).then_some((words, byte_len))
}

fn matches_vertex_records_header(
    representation: &[u8],
    candidate_end: usize,
    expected_vertex_bindings: u64,
) -> bool {
    let Some(header_end) = candidate_end.checked_add(20) else {
        return false;
    };
    let Some(envelope) = representation.get(candidate_end..header_end) else {
        return false;
    };
    let Some(bindings) = View::u64_le_at(envelope, 4) else {
        return false;
    };
    let quantization = &envelope[12..16];
    let Some(topological_vertex_count) = View::u32_le_at(envelope, 16) else {
        return false;
    };
    let vertex_attribute_count = if topological_vertex_count == 0 {
        0
    } else {
        let Some(count) = View::u32_le_at(representation, header_end) else {
            return false;
        };
        count
    };
    bindings == expected_vertex_bindings
        && quantization[0] <= 24
        && quantization[1] <= 13
        && quantization[2] <= 24
        && quantization[3] <= 24
        && i32::try_from(topological_vertex_count).is_ok()
        && i32::try_from(vertex_attribute_count).is_ok()
}

/// Frames the complete JT 9 topological packet sequence by locating the unique
/// high-degree lane framing whose trailing vertex-records header matches
/// `expected_vertex_bindings`.
///
/// Supports both the standard counted raw `u32` high-degree mask vector
/// (`codec = 0`, `count:u32 LE, words[count]:u32 LE`) and one or more
/// `Int32CDP2`-framed high-degree lanes.
pub fn jt9_topology_packet_frames(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    representation: &[u8],
    expected_vertex_bindings: u64,
) -> Result<Option<Vec<PacketFrame>>, CodecError> {
    let probe = ArithmeticWorkBound::default();
    let mut chain = PacketChain::new(representation);
    let Some(prefix_end) = chain.end_of(ctx, &probe, LAST_PREFIX_PACKET)? else {
        work_bound.include(&probe);
        return Ok(None);
    };
    if let Some(raw_frames) = jt9_topology_raw_high_degree_frames(
        ctx,
        &probe,
        representation,
        prefix_end,
        expected_vertex_bindings,
    )? {
        let mut frames = chain.frames;
        frames.truncate(PREFIX_PACKET_COUNT);
        frames.extend(raw_frames);
        return Ok(Some(frames));
    }
    let lane_count = jt9_topology_high_degree_lane_search(
        ctx,
        &probe,
        &mut chain,
        prefix_end,
        expected_vertex_bindings,
    )?;
    let Some(lane_count) = lane_count else {
        work_bound.include(&probe);
        return Ok(None);
    };
    let mut frames = chain.frames;
    let Some(total_frames) = PREFIX_PACKET_COUNT
        .checked_add(lane_count)
        .and_then(|count| count.checked_add(SPLIT_PACKET_COUNT))
    else {
        return Ok(None);
    };
    frames.truncate(total_frames);
    Ok(Some(frames))
}

fn jt9_topology_raw_high_degree_frames(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    representation: &[u8],
    prefix_end: usize,
    expected_vertex_bindings: u64,
) -> Result<Option<[PacketFrame; 3]>, CodecError> {
    let Some(hd_frame) = representation.get(prefix_end..).and_then(frame_raw_u32_vec) else {
        return Ok(None);
    };
    let Some(split0_start) = prefix_end.checked_add(hd_frame.2) else {
        return Ok(None);
    };
    let Some(split0_frame) = representation
        .get(split0_start..)
        .map(|bytes| frame_int32_cdp2(ctx, work_bound, bytes))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let Some(split1_start) = split0_start.checked_add(split0_frame.2) else {
        return Ok(None);
    };
    let Some(split1_frame) = representation
        .get(split1_start..)
        .map(|bytes| frame_int32_cdp2(ctx, work_bound, bytes))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let Some(candidate_end) = split1_start.checked_add(split1_frame.2) else {
        return Ok(None);
    };
    Ok(
        matches_vertex_records_header(representation, candidate_end, expected_vertex_bindings)
            .then_some([hd_frame, split0_frame, split1_frame]),
    )
}

fn jt9_topology_high_degree_lane_search(
    ctx: &DecodeContext<'_>,
    work_bound: &ArithmeticWorkBound,
    chain: &mut PacketChain<'_>,
    mut cursor: usize,
    expected_vertex_bindings: u64,
) -> Result<Option<usize>, CodecError> {
    let representation = chain.representation;
    let mut match_count = 0usize;
    let mut matched_lane_count = 0usize;
    let mut lane_count = 0usize;
    while cursor < representation.len() {
        let Some(next_lane_count) = lane_count.checked_add(1) else {
            break;
        };
        lane_count = next_lane_count;
        let Some(last_lane) = LAST_PREFIX_PACKET.checked_add(lane_count) else {
            break;
        };
        let Some(end) = chain.end_of(ctx, work_bound, last_lane)? else {
            break;
        };
        cursor = end;
        let Some(split_end_index) = last_lane.checked_add(SPLIT_PACKET_COUNT) else {
            continue;
        };
        let Some(candidate_end) = chain.end_of(ctx, work_bound, split_end_index)? else {
            continue;
        };
        if matches_vertex_records_header(representation, candidate_end, expected_vertex_bindings) {
            let Some(next_match_count) = match_count.checked_add(1) else {
                return Ok(None);
            };
            match_count = next_match_count;
            matched_lane_count = lane_count;
        }
    }
    Ok((match_count == 1).then_some(matched_lane_count))
}

#[cfg(test)]
mod tests;
