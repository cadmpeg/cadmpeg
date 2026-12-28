// SPDX-License-Identifier: Apache-2.0
//! Sketch visibility, placement and the frame a sketch is placed on.

use super::feature::scope_layout::sole;
use super::identity::{
    require_identity_rows, DesignAffineTransform, DesignEntityId, Located, IDENTITY_MATRIX,
};
use super::references::DesignClassTag;
use crate::ids::native_stream;
use crate::layout::sketch_explicit_member_head as marked_head;
use crate::layout::sketch_null_compact_member_head as null_compact;
use crate::layout::sketch_null_explicit_member_head as null_head;
use crate::layout::sketch_short_explicit_member_head as short_head;
use crate::layout::sketch_typed_compact_member_head as typed_compact;
use crate::layout::sketch_typed_explicit_member_head as typed_head;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

cadmpeg_core::named_optional_field!(deserialize_scope_record_index, u32, "scope_record_index");
cadmpeg_core::named_optional_field!(deserialize_transform_offset, u64, "transform_offset");
cadmpeg_core::named_optional_field!(deserialize_visibility, DesignSketchVisibility, "visibility");
cadmpeg_core::named_optional_field!(
    deserialize_ordinal_collection,
    std::num::NonZeroU64,
    "ordinal_collection"
);
cadmpeg_core::named_optional_field!(deserialize_display_name, String, "display_name");
/// Typed sketch-container visibility bound to a Design sketch entity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignSketchVisibilityWire",
    into = "DesignSketchVisibilityWire"
)]
pub struct DesignSketchVisibility {
    /// One-based ordinal among sketch Geometry members in the referenced collection.
    pub stream_ordinal: NonZeroU32,
    stream_ordinal_offset: u64,
    /// Direct display visibility.
    pub visible: bool,
    pub sketch_flag: bool,
    pub ordinal_collection: Option<std::num::NonZeroU64>,
}

impl DesignSketchVisibility {
    pub fn new(
        stream_ordinal: NonZeroU32,
        stream_ordinal_offset: u64,
        visible: bool,
    ) -> Result<Self, String> {
        stream_ordinal_offset
            .checked_add(5)
            .ok_or("stream_ordinal_offset overflows visible_offset")?;
        Ok(Self {
            stream_ordinal,
            stream_ordinal_offset,
            visible,
            sketch_flag: false,
            ordinal_collection: None,
        })
    }

    pub fn stream_ordinal_offset(&self) -> u64 {
        self.stream_ordinal_offset
    }

    pub fn visible_offset(&self) -> u64 {
        self.stream_ordinal_offset + 5
    }
}

#[derive(Serialize, Deserialize)]
struct DesignSketchVisibilityWire {
    stream_ordinal: u32,
    stream_ordinal_offset: u64,
    visible_offset: u64,
    visible: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    sketch_flag: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_ordinal_collection"
    )]
    ordinal_collection: Option<std::num::NonZeroU64>,
}

impl TryFrom<DesignSketchVisibilityWire> for DesignSketchVisibility {
    type Error = String;

    fn try_from(wire: DesignSketchVisibilityWire) -> Result<Self, Self::Error> {
        let mut value = Self::new(
            NonZeroU32::new(wire.stream_ordinal).ok_or("stream_ordinal must be nonzero")?,
            wire.stream_ordinal_offset,
            wire.visible,
        )?;
        value.sketch_flag = wire.sketch_flag;
        value.ordinal_collection = wire.ordinal_collection;
        if wire.visible_offset != value.visible_offset() {
            return Err("visible_offset must equal stream_ordinal_offset + 5".into());
        }
        Ok(value)
    }
}

impl From<DesignSketchVisibility> for DesignSketchVisibilityWire {
    fn from(value: DesignSketchVisibility) -> Self {
        Self {
            stream_ordinal: value.stream_ordinal.get(),
            stream_ordinal_offset: value.stream_ordinal_offset(),
            visible_offset: value.visible_offset(),
            visible: value.visible,
            sketch_flag: value.sketch_flag,
            ordinal_collection: value.ordinal_collection,
        }
    }
}

/// Local-to-model placement frame referenced by a Design sketch scope.
#[derive(Debug, PartialEq, Deserialize, Clone)]
#[serde(try_from = "DesignSketchPlacementWire")]
pub struct DesignSketchPlacement {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Owning parameter scope, when the sketch has a parameter scope.
    pub scope_record_index: Option<u32>,
    /// Full Design entity id of the placed sketch.
    pub entity_id: DesignEntityId,
    /// User-assigned browser display name when distinct from `entity_id`.
    pub display_name: Option<String>,
    /// Typed sketch-container visibility for the placed sketch entity.
    pub visibility: Option<DesignSketchVisibility>,
    /// Source dynamic three-digit ASCII primary class tag.
    pub class_tag: DesignClassTag,
    /// Shared logical record identity.
    pub record_index: u32,
    /// Source dynamic class tag of the paired header.
    pub paired_class_tag: DesignClassTag,
    /// Source layout and its checked placement matrix and byte extent.
    pub frame: DesignSketchFrame,
}

/// Whether two matrices in centimetres are stored copies of one placement:
/// they differ by no more than the rounding of their entries.
pub fn placements_agree(left: [[f64; 4]; 4], right: [[f64; 4]; 4]) -> bool {
    const EPS_ENTRY_REL: f64 = 1.0e-10;
    Transform::from_matrix(left)
        .zip(Transform::from_matrix(right))
        .is_some_and(|(left, right)| {
            let size = left.translation().norm().max(1.0);
            left.agrees_with(right, EPS_ENTRY_REL * size, EPS_ENTRY_REL)
        })
}

/// A finite affine placement with orthonormal basis columns.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "[[f64; 4]; 4]", into = "[[f64; 4]; 4]")]
pub struct SketchPlacementMatrix(DesignAffineTransform);

impl SketchPlacementMatrix {
    pub const IDENTITY: Self = Self(DesignAffineTransform::IDENTITY);
    pub fn rows(self) -> [[f64; 4]; 4] {
        self.0.rows()
    }
    /// The stored matrix at `offset`, or `None` for the encoded identity form,
    /// which has no offset.
    pub(super) fn stored_at(self, offset: Option<u64>) -> Result<Option<Located<Self>>, String> {
        match offset {
            Some(offset) => Ok(Some(Located {
                value: self,
                offset,
            })),
            None => require_identity_rows(&self.0).map(|()| None),
        }
    }
    /// Whether the basis columns form a right-handed frame.
    pub fn is_right_handed(&self) -> bool {
        Transform::from_matrix(self.rows())
            .and_then(Transform::orientation)
            .is_some_and(|sign| sign > 0.0)
    }
    /// Whether [`placements_agree`] holds for `self` and `other`.
    pub fn agrees_with(self, other: Self) -> bool {
        placements_agree(self.rows(), other.rows())
    }
    pub fn iter(&self) -> std::slice::Iter<'_, [f64; 4]> {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a SketchPlacementMatrix {
    type Item = &'a [f64; 4];
    type IntoIter = std::slice::Iter<'a, [f64; 4]>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl AsRef<[[f64; 4]; 4]> for SketchPlacementMatrix {
    fn as_ref(&self) -> &[[f64; 4]; 4] {
        &self.0
    }
}

impl std::ops::Index<usize> for SketchPlacementMatrix {
    type Output = [f64; 4];
    fn index(&self, index: usize) -> &Self::Output {
        &self.0[index]
    }
}

impl From<SketchPlacementMatrix> for [[f64; 4]; 4] {
    fn from(matrix: SketchPlacementMatrix) -> Self {
        matrix.0.rows()
    }
}

impl TryFrom<[[f64; 4]; 4]> for SketchPlacementMatrix {
    type Error = String;
    fn try_from(value: [[f64; 4]; 4]) -> Result<Self, Self::Error> {
        const EPS_ORTHONORMAL: f64 = 1.0e-10;
        let (placement, map) = DesignAffineTransform::with_map(value)?;
        (map.rigid_deviation() <= EPS_ORTHONORMAL)
            .then_some(Self(placement))
            .ok_or_else(|| "transform must have orthonormal columns".into())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum DesignSketchFrameForm {
    ScopeCompact,
    ScopeGenesisCompact,
    ScopeLegacy305(SketchPlacementMatrix),
    ScopeLegacy325(SketchPlacementMatrix),
    ScopeExplicit(SketchPlacementMatrix),
    ScopeGenesisExplicit(SketchPlacementMatrix),
    MemberCompact {
        paired_byte_offset: u64,
    },
    MemberTypedCompact {
        paired_byte_offset: u64,
    },
    MemberNullCompact {
        paired_byte_offset: u64,
    },
    MemberNullExplicit {
        paired_byte_offset: u64,
        transform: SketchPlacementMatrix,
    },
    MemberShortExplicit {
        paired_byte_offset: u64,
        transform: SketchPlacementMatrix,
    },
    MemberExplicit {
        paired_byte_offset: u64,
        transform: SketchPlacementMatrix,
        typed_reference: bool,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DesignSketchFrame {
    byte_offset: u64,
    form: DesignSketchFrameForm,
}

impl DesignSketchFrame {
    pub fn form(&self) -> &DesignSketchFrameForm {
        &self.form
    }
    pub fn new(byte_offset: u64, form: DesignSketchFrameForm) -> Result<Self, String> {
        let value = Self { byte_offset, form };
        byte_offset
            .checked_add(value.frame_length())
            .ok_or("byte_offset overflows the sketch frame extent")?;
        Ok(value)
    }
    fn frame_length(&self) -> u64 {
        match self.form {
            DesignSketchFrameForm::ScopeCompact => 201,
            DesignSketchFrameForm::ScopeGenesisCompact => 213,
            DesignSketchFrameForm::ScopeLegacy305(_) => 305,
            DesignSketchFrameForm::ScopeLegacy325(_) => 325,
            DesignSketchFrameForm::ScopeExplicit(_) => 329,
            DesignSketchFrameForm::ScopeGenesisExplicit(_) => 341,
            DesignSketchFrameForm::MemberCompact { .. } => 34,
            DesignSketchFrameForm::MemberTypedCompact { .. } => {
                cadmpeg_core::decode::u64_from_index(typed_compact::LEN)
            }
            DesignSketchFrameForm::MemberNullCompact { .. } => {
                cadmpeg_core::decode::u64_from_index(null_compact::LEN)
            }
            DesignSketchFrameForm::MemberNullExplicit { .. } => {
                cadmpeg_core::decode::u64_from_index(null_head::LEN)
            }
            DesignSketchFrameForm::MemberShortExplicit { .. } => {
                cadmpeg_core::decode::u64_from_index(short_head::LEN)
            }
            DesignSketchFrameForm::MemberExplicit {
                typed_reference, ..
            } => {
                if typed_reference {
                    cadmpeg_core::decode::u64_from_index(typed_head::LEN)
                } else {
                    cadmpeg_core::decode::u64_from_index(marked_head::LEN)
                }
            }
        }
    }
    fn transform(&self) -> &[[f64; 4]; 4] {
        match &self.form {
            DesignSketchFrameForm::ScopeCompact
            | DesignSketchFrameForm::ScopeGenesisCompact
            | DesignSketchFrameForm::MemberCompact { .. }
            | DesignSketchFrameForm::MemberTypedCompact { .. }
            | DesignSketchFrameForm::MemberNullCompact { .. } => &IDENTITY_MATRIX,
            DesignSketchFrameForm::ScopeLegacy305(matrix)
            | DesignSketchFrameForm::ScopeLegacy325(matrix)
            | DesignSketchFrameForm::ScopeExplicit(matrix)
            | DesignSketchFrameForm::ScopeGenesisExplicit(matrix)
            | DesignSketchFrameForm::MemberNullExplicit {
                transform: matrix, ..
            }
            | DesignSketchFrameForm::MemberShortExplicit {
                transform: matrix, ..
            }
            | DesignSketchFrameForm::MemberExplicit {
                transform: matrix, ..
            } => &matrix.0,
        }
    }
    fn transform_offset(&self) -> Option<u64> {
        let relative = match self.form {
            DesignSketchFrameForm::ScopeCompact
            | DesignSketchFrameForm::ScopeGenesisCompact
            | DesignSketchFrameForm::MemberCompact { .. }
            | DesignSketchFrameForm::MemberTypedCompact { .. }
            | DesignSketchFrameForm::MemberNullCompact { .. } => return None,
            DesignSketchFrameForm::ScopeLegacy305(_) | DesignSketchFrameForm::ScopeLegacy325(_) => {
                48
            }
            DesignSketchFrameForm::ScopeExplicit(_) => 55,
            DesignSketchFrameForm::ScopeGenesisExplicit(_) => 66,
            DesignSketchFrameForm::MemberNullExplicit { .. } => {
                cadmpeg_core::decode::u64_from_index(null_head::TRANSFORM)
            }
            DesignSketchFrameForm::MemberShortExplicit { .. } => {
                cadmpeg_core::decode::u64_from_index(short_head::TRANSFORM)
            }
            DesignSketchFrameForm::MemberExplicit {
                typed_reference, ..
            } => cadmpeg_core::decode::u64_from_index(if typed_reference {
                typed_head::TRANSFORM
            } else {
                marked_head::TRANSFORM
            }),
        };
        Some(self.byte_offset + relative)
    }
    pub(super) fn paired_byte_offset(&self) -> u64 {
        match self.form {
            DesignSketchFrameForm::MemberCompact { paired_byte_offset }
            | DesignSketchFrameForm::MemberTypedCompact { paired_byte_offset }
            | DesignSketchFrameForm::MemberNullCompact { paired_byte_offset }
            | DesignSketchFrameForm::MemberNullExplicit {
                paired_byte_offset, ..
            }
            | DesignSketchFrameForm::MemberShortExplicit {
                paired_byte_offset, ..
            }
            | DesignSketchFrameForm::MemberExplicit {
                paired_byte_offset, ..
            } => paired_byte_offset,
            _ => self.byte_offset + self.frame_length(),
        }
    }
}

impl DesignSketchPlacement {
    fn sole_in_stream<'a>(
        placements: &'a [Self],
        stream: &str,
        mut matches: impl FnMut(&Self) -> bool,
    ) -> Option<&'a Self> {
        sole(
            placements.iter().filter(|placement| {
                native_stream(&placement.id) == Some(stream) && matches(placement)
            }),
        )
    }

    pub fn sole_of_sketch<'a>(
        placements: &'a [Self],
        stream: &str,
        entity: &DesignEntityId,
    ) -> Option<&'a Self> {
        Self::sole_in_stream(placements, stream, |placement| {
            placement.entity_id == *entity
        })
    }

    /// The stream and the entity suffix by which the records of the Sketch name
    /// their owner. `None` when no record can.
    pub fn owner_key(&self) -> Option<(&str, u32)> {
        Some((
            native_stream(&self.id)?,
            u32::try_from(self.entity_id.suffix()).ok()?,
        ))
    }

    pub fn sole_of_suffix<'a>(
        placements: &'a [Self],
        stream: &str,
        suffix: u64,
    ) -> Option<&'a Self> {
        Self::sole_in_stream(placements, stream, |placement| {
            placement.entity_id.suffix() == suffix
        })
    }

    pub fn byte_offset(&self) -> u64 {
        self.frame.byte_offset
    }
    pub fn frame_length(&self) -> u64 {
        self.frame.frame_length()
    }
    pub fn transform(&self) -> &[[f64; 4]; 4] {
        self.frame.transform()
    }
    pub fn transform_offset(&self) -> Option<u64> {
        self.frame.transform_offset()
    }
    pub fn paired_byte_offset(&self) -> u64 {
        self.frame.paired_byte_offset()
    }
    pub fn member_run_head(&self) -> bool {
        matches!(
            self.frame.form,
            DesignSketchFrameForm::MemberCompact { .. }
                | DesignSketchFrameForm::MemberTypedCompact { .. }
                | DesignSketchFrameForm::MemberNullCompact { .. }
                | DesignSketchFrameForm::MemberNullExplicit { .. }
                | DesignSketchFrameForm::MemberShortExplicit { .. }
                | DesignSketchFrameForm::MemberExplicit { .. }
        )
    }
    pub fn normal(&self) -> Option<UnitVector3> {
        let rows = self.transform();
        UnitVector3::normalized(Vector3::new(rows[0][2], rows[1][2], rows[2][2]))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignSketchPlacementWire {
    /// Globally unique deterministic identifier for this native record.
    id: String,
    /// Owning parameter-scope record; absent when the sketch has no parameter
    /// scope. A localized Sketch scope can own a member-run head placement
    /// through record interval order without directly referencing it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scope_record_index"
    )]
    scope_record_index: Option<u32>,
    /// Full Design entity id of the placed sketch.
    entity_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_display_name"
    )]
    display_name: Option<String>,
    /// Typed sketch-container visibility for the placed sketch entity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visibility"
    )]
    visibility: Option<DesignSketchVisibility>,
    /// Byte offset of the primary indexed record header.
    byte_offset: u64,
    /// Source per-file dynamic three-digit ASCII primary class tag.
    class_tag: String,
    /// Shared logical record identity.
    record_index: u32,
    /// Byte length from the primary header to the paired header.
    frame_length: u64,
    /// Row-major local-to-model affine transform.
    transform: [[f64; 4]; 4],
    /// Byte offset of the explicit 16-f64 matrix; absent for the compact identity form.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform_offset"
    )]
    transform_offset: Option<u64>,
    /// Per-file dynamic class tag of the paired header.
    paired_class_tag: String,
    /// Byte offset of the paired indexed record header.
    paired_byte_offset: u64,
    /// Whether this placement is the transform-carrying member-run head
    /// record named by the sketch entity's paired record rather than a
    /// parameter-scope placement frame.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    member_run_head: bool,
}

impl Serialize for DesignSketchPlacement {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            scope_record_index: Option<u32>,
            entity_id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            display_name: Option<&'a str>,
            #[serde(skip_serializing_if = "Option::is_none")]
            visibility: Option<DesignSketchVisibility>,
            byte_offset: u64,
            class_tag: &'a str,
            record_index: u32,
            frame_length: u64,
            transform: [[f64; 4]; 4],
            #[serde(skip_serializing_if = "Option::is_none")]
            transform_offset: Option<u64>,
            paired_class_tag: &'a str,
            paired_byte_offset: u64,
            #[serde(skip_serializing_if = "std::ops::Not::not")]
            member_run_head: bool,
        }
        WireRef {
            id: &self.id,
            scope_record_index: self.scope_record_index,
            entity_id: self.entity_id.as_str(),
            display_name: self.display_name.as_deref(),
            visibility: self.visibility,
            byte_offset: self.byte_offset(),
            class_tag: self.class_tag.as_str(),
            record_index: self.record_index,
            frame_length: self.frame_length(),
            transform: *self.transform(),
            transform_offset: self.transform_offset(),
            paired_class_tag: self.paired_class_tag.as_str(),
            paired_byte_offset: self.paired_byte_offset(),
            member_run_head: self.member_run_head(),
        }
        .serialize(serializer)
    }
}

impl TryFrom<DesignSketchPlacementWire> for DesignSketchPlacement {
    type Error = String;
    fn try_from(wire: DesignSketchPlacementWire) -> Result<Self, Self::Error> {
        use DesignSketchFrameForm as Form;
        let entity_id = DesignEntityId::try_from(wire.entity_id)?;
        if let Some(name) = wire.display_name.as_deref() {
            if !super::identity::validate_display_name(name) {
                return Err(
                    "display_name must be a non-blank 1..=256 UTF-16 string without control characters"
                        .into(),
                );
            }
        }

        let form = match (wire.member_run_head, wire.frame_length) {
            (false, 201) => Form::ScopeCompact,
            (false, 213) => Form::ScopeGenesisCompact,
            (false, 305) => Form::ScopeLegacy305(wire.transform.try_into()?),
            (false, 325) => Form::ScopeLegacy325(wire.transform.try_into()?),
            (false, 329) => Form::ScopeExplicit(wire.transform.try_into()?),
            (false, 341) => Form::ScopeGenesisExplicit(wire.transform.try_into()?),
            (true, 34) => Form::MemberCompact {
                paired_byte_offset: wire.paired_byte_offset,
            },
            (true, length)
                if length == cadmpeg_core::decode::u64_from_index(typed_compact::LEN) =>
            {
                Form::MemberTypedCompact {
                    paired_byte_offset: wire.paired_byte_offset,
                }
            }
            (true, length) if length == cadmpeg_core::decode::u64_from_index(null_compact::LEN) => {
                Form::MemberNullCompact {
                    paired_byte_offset: wire.paired_byte_offset,
                }
            }
            (true, length) if length == cadmpeg_core::decode::u64_from_index(null_head::LEN) => {
                Form::MemberNullExplicit {
                    paired_byte_offset: wire.paired_byte_offset,
                    transform: wire.transform.try_into()?,
                }
            }
            (true, length) if length == cadmpeg_core::decode::u64_from_index(short_head::LEN) => {
                Form::MemberShortExplicit {
                    paired_byte_offset: wire.paired_byte_offset,
                    transform: wire.transform.try_into()?,
                }
            }
            (true, length @ (162 | 202)) => Form::MemberExplicit {
                paired_byte_offset: wire.paired_byte_offset,
                transform: wire.transform.try_into()?,
                typed_reference: length == 202,
            },
            _ => return Err("frame_length is invalid for member_run_head".into()),
        };
        let frame = DesignSketchFrame::new(wire.byte_offset, form)?;
        if frame.transform_offset().is_none() {
            require_identity_rows(&wire.transform)?;
        }
        if wire.transform_offset != frame.transform_offset() {
            return Err("transform_offset disagrees with the sketch frame layout".into());
        }
        if wire.paired_byte_offset != frame.paired_byte_offset() {
            return Err("paired_byte_offset disagrees with the sketch frame extent".into());
        }
        Ok(Self {
            id: wire.id,
            scope_record_index: wire.scope_record_index,
            entity_id,
            display_name: wire.display_name,
            visibility: wire.visibility,
            class_tag: DesignClassTag::try_from(wire.class_tag)?,
            record_index: wire.record_index,
            paired_class_tag: DesignClassTag::try_from(wire.paired_class_tag)
                .map_err(|error| format!("paired_class_tag: {error}"))?,
            frame,
        })
    }
}

#[cfg(test)]
impl From<DesignSketchPlacement> for DesignSketchPlacementWire {
    fn from(value: DesignSketchPlacement) -> Self {
        let byte_offset = value.byte_offset();
        let frame_length = value.frame_length();
        let transform = *value.transform();
        let transform_offset = value.transform_offset();
        let paired_byte_offset = value.paired_byte_offset();
        let member_run_head = value.member_run_head();
        Self {
            id: value.id,
            scope_record_index: value.scope_record_index,
            entity_id: value.entity_id.into_string(),
            display_name: value.display_name,
            visibility: value.visibility,
            byte_offset,
            class_tag: value.class_tag.into(),
            record_index: value.record_index,
            frame_length,
            transform,
            transform_offset,
            paired_class_tag: value.paired_class_tag.into(),
            paired_byte_offset,
            member_run_head,
        }
    }
}

#[cfg(test)]
mod tests;
