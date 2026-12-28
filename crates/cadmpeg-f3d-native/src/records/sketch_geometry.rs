// SPDX-License-Identifier: Apache-2.0
//! Sketch text, points, curves, surfaces and NURBS poles.

use cadmpeg_ir::native::bytes::NativeBytes;

use super::feature::extrude::limit_face::DesignOccurrencePlace;
use super::references::DesignClassTag;
use super::serde_column::SliceColumn;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, NonNegativeReal, PositiveLength, PositiveReal,
};
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector3};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::topology::Color;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

cadmpeg_core::named_optional_field!(deserialize_anchor, Point2, "anchor");
cadmpeg_core::named_optional_field!(deserialize_planar_z_noise, [f64; 3], "planar_z_noise");
cadmpeg_core::named_optional_field!(deserialize_tail_marker, u8, "tail_marker");
cadmpeg_core::named_optional_field!(deserialize_construction, bool, "construction");
cadmpeg_core::named_optional_field!(deserialize_fixed, bool, "fixed");
cadmpeg_core::named_optional_field!(deserialize_base_id, u64, "base_id");
cadmpeg_core::named_optional_field!(deserialize_closure, SketchPointClosureSerde, "closure");
cadmpeg_core::named_optional_field!(deserialize_entity_genesis, u64, "entity_genesis");
cadmpeg_core::named_optional_field!(deserialize_first_reference, u32, "first_reference");
cadmpeg_core::named_optional_field!(deserialize_geometry, SketchCurveGeometry, "geometry");
cadmpeg_core::named_optional_field!(
    deserialize_horizontal_alignment,
    u32,
    "horizontal_alignment"
);
cadmpeg_core::named_optional_field!(deserialize_owner_reference, u32, "owner_reference");
cadmpeg_core::named_optional_field!(deserialize_geometry_group, u32, "geometry_group");
cadmpeg_core::named_optional_field!(deserialize_persistent_id, u64, "persistent_id");
cadmpeg_core::named_optional_field!(deserialize_rotation, f64, "rotation");
cadmpeg_core::named_optional_field!(deserialize_second_reference, u32, "second_reference");
cadmpeg_core::named_optional_field!(deserialize_vertical_alignment, u32, "vertical_alignment");
cadmpeg_core::named_optional_field!(deserialize_width_factor, f64, "width_factor");
/// One text entity in a Fusion sketch coordinate system.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SketchTextSerde")]
pub struct SketchText {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Index of this text record within the `BulkStream` tree.
    pub record_index: u32,
    /// Owning sketch record index.
    pub owner_reference: u32,
    /// Source per-file dynamic ASCII class tag naming this record's type.
    pub class_tag: DesignClassTag,
    /// Record version of this record's class, from its Design `MetaStream` type
    /// table. It selects the member sequence the record was written under.
    pub class_version: u32,
    /// Byte offset of this record within its Design `BulkStream`.
    pub byte_offset: u64,
    /// Optional `EntityGenesis` origin bitfield.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_genesis: Option<u64>,
    /// Persistent identity of the text entity. A `txt_tag` record below class
    /// version 4 writes no identity key and stores none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent_id: Option<u64>,
    /// Persistent base identity, a property key absent from some records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_id: Option<u64>,
    /// Unicode text content.
    pub text: String,
    /// Font-family name.
    pub font_family: String,
    /// Numeric font weight stored by the sketch-text class.
    pub font_weight: i32,
    /// Nominal text height in millimetres.
    pub height: PositiveLength,
    /// Display colour of the glyphs. Both identity forms store it, so it is
    /// never absent. `SketchGeometry` carries no display attribute on any
    /// variant, so the colour stays on the native record.
    pub color: Color,
    /// Identity-form layout: `txt_tag` placement or `textex_tag` width, alignment,
    /// and parameter references.
    pub layout: SketchTextLayout,
    /// Complete source record bytes for native replay and rewrite.
    pub raw_bytes: NativeBytes<Vec<u8>>,
}

impl Serialize for SketchText {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            record_index: u32,
            owner_reference: u32,
            class_tag: &'a str,
            class_version: u32,
            byte_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            entity_genesis: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            persistent_id: Option<u64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            base_id: Option<u64>,
            text: &'a str,
            font_family: &'a str,
            font_weight: i32,
            height: f64,
            #[serde(skip_serializing_if = "Option::is_none")]
            width_factor: Option<f64>,
            color: Color,
            #[serde(skip_serializing_if = "Option::is_none")]
            anchor: Option<Point2>,
            #[serde(skip_serializing_if = "Option::is_none")]
            rotation: Option<f64>,
            #[serde(skip_serializing_if = "Option::is_none")]
            horizontal_alignment: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            vertical_alignment: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            first_reference: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            second_reference: Option<u32>,
            raw_bytes: NativeBytes<&'a [u8]>,
        }
        let placement = self.placement();
        let alignment = self.alignment();
        WireRef {
            id: &self.id,
            record_index: self.record_index,
            owner_reference: self.owner_reference,
            class_tag: self.class_tag.as_str(),
            class_version: self.class_version,
            byte_offset: self.byte_offset,
            entity_genesis: self.entity_genesis,
            persistent_id: self.persistent_id,
            base_id: self.base_id,
            text: &self.text,
            font_family: &self.font_family,
            font_weight: self.font_weight,
            height: self.height.get(),
            width_factor: self.width_factor().map(NonNegativeReal::get),
            color: self.color,
            anchor: placement.map(|value| value.anchor.get()),
            rotation: placement.map(|value| value.rotation.get()),
            horizontal_alignment: alignment.map(|value| value.horizontal),
            vertical_alignment: alignment.map(|value| value.vertical),
            first_reference: match self.layout {
                SketchTextLayout::TxtTag { .. } => None,
                SketchTextLayout::TextexTag {
                    first_reference, ..
                } => first_reference,
            },
            second_reference: match self.layout {
                SketchTextLayout::TxtTag { .. } => None,
                SketchTextLayout::TextexTag {
                    second_reference, ..
                } => second_reference,
            },
            raw_bytes: (&self.raw_bytes).into(),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SketchTextAlignment {
    pub horizontal: u32,
    pub vertical: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SketchTextLayout {
    TxtTag {
        placement: TextPlacement<FinitePoint2>,
    },
    TextexTag {
        width_factor: NonNegativeReal,
        alignment: Option<SketchTextAlignment>,
        first_reference: Option<u32>,
        second_reference: Option<u32>,
        placement: Option<TextPlacement<FinitePoint2>>,
    },
}

impl SketchText {
    pub fn width_factor(&self) -> Option<NonNegativeReal> {
        match self.layout {
            SketchTextLayout::TxtTag { .. } => None,
            SketchTextLayout::TextexTag { width_factor, .. } => Some(width_factor),
        }
    }

    pub fn placement(&self) -> Option<TextPlacement<FinitePoint2>> {
        match self.layout {
            SketchTextLayout::TxtTag { placement } => Some(placement),
            SketchTextLayout::TextexTag { placement, .. } => placement,
        }
    }

    pub fn alignment(&self) -> Option<SketchTextAlignment> {
        match self.layout {
            SketchTextLayout::TxtTag { .. } => None,
            SketchTextLayout::TextexTag { alignment, .. } => alignment,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SketchTextSerde {
    id: String,
    record_index: u32,
    owner_reference: u32,
    class_tag: String,
    class_version: u32,
    byte_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_genesis"
    )]
    entity_genesis: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_persistent_id"
    )]
    persistent_id: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_base_id"
    )]
    base_id: Option<u64>,
    text: String,
    font_family: String,
    font_weight: i32,
    height: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_width_factor"
    )]
    width_factor: Option<f64>,
    color: Color,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_anchor"
    )]
    anchor: Option<Point2>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rotation"
    )]
    rotation: Option<f64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_horizontal_alignment"
    )]
    horizontal_alignment: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_vertical_alignment"
    )]
    vertical_alignment: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_reference"
    )]
    first_reference: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_reference"
    )]
    second_reference: Option<u32>,
    raw_bytes: NativeBytes<Vec<u8>>,
}

impl TryFrom<SketchTextSerde> for SketchText {
    type Error = String;

    fn try_from(wire: SketchTextSerde) -> Result<Self, Self::Error> {
        let placement = match (wire.anchor, wire.rotation) {
            (None, None) => None,
            (Some(anchor), Some(rotation)) => Some(TextPlacement {
                anchor: FinitePoint2::new(anchor).ok_or("sketch text anchor must be finite")?,
                rotation: Angle::new(rotation).ok_or("sketch text rotation must be finite")?,
            }),
            _ => return Err("sketch text anchor and rotation must occur together".into()),
        };
        let alignment =
            match (wire.horizontal_alignment, wire.vertical_alignment) {
                (None, None) => None,
                (Some(horizontal), Some(vertical)) => Some(SketchTextAlignment {
                    horizontal,
                    vertical,
                }),
                _ => return Err(
                    "sketch text horizontal_alignment and vertical_alignment must occur together"
                        .into(),
                ),
            };
        let layout = match (
            wire.width_factor,
            alignment,
            wire.first_reference,
            wire.second_reference,
            placement,
        ) {
            (None, None, None, None, Some(placement)) => SketchTextLayout::TxtTag { placement },
            (Some(width_factor), alignment, first_reference, second_reference, placement) => {
                SketchTextLayout::TextexTag {
                    width_factor: NonNegativeReal::new(width_factor)
                        .ok_or("sketch text width_factor must be finite and nonnegative")?,
                    alignment,
                    first_reference,
                    second_reference,
                    placement,
                }
            }
            _ => {
                return Err(
                    "sketch text layout disagrees with width_factor, alignment, and placement"
                        .into(),
                )
            }
        };
        Ok(Self {
            id: wire.id,
            record_index: wire.record_index,
            owner_reference: wire.owner_reference,
            class_tag: wire.class_tag.try_into()?,
            class_version: wire.class_version,
            byte_offset: wire.byte_offset,
            entity_genesis: wire.entity_genesis,
            persistent_id: wire.persistent_id,
            base_id: wire.base_id,
            text: wire.text,
            font_family: wire.font_family,
            font_weight: wire.font_weight,
            height: PositiveLength::new(wire.height)
                .ok_or("sketch text height must be positive and finite")?,
            color: wire.color,
            layout,
            raw_bytes: (wire.raw_bytes),
        })
    }
}

#[cfg(test)]
impl From<SketchText> for SketchTextSerde {
    fn from(text: SketchText) -> Self {
        let (width_factor, alignment, first_reference, second_reference, placement) =
            match text.layout {
                SketchTextLayout::TxtTag { placement } => (None, None, None, None, Some(placement)),
                SketchTextLayout::TextexTag {
                    width_factor,
                    alignment,
                    first_reference,
                    second_reference,
                    placement,
                } => (
                    Some(width_factor.get()),
                    alignment,
                    first_reference,
                    second_reference,
                    placement,
                ),
            };
        Self {
            id: text.id,
            record_index: text.record_index,
            owner_reference: text.owner_reference,
            class_tag: text.class_tag.into(),
            class_version: text.class_version,
            byte_offset: text.byte_offset,
            entity_genesis: text.entity_genesis,
            persistent_id: text.persistent_id,
            base_id: text.base_id,
            text: text.text,
            font_family: text.font_family,
            font_weight: text.font_weight,
            height: text.height.get(),
            width_factor,
            color: text.color,
            anchor: placement.map(|value| value.anchor.get()),
            rotation: placement.map(|value| value.rotation.get()),
            horizontal_alignment: alignment.map(|value| value.horizontal),
            vertical_alignment: alignment.map(|value| value.vertical),
            first_reference,
            second_reference,
            raw_bytes: (text.raw_bytes),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchPointClosure {
    Selector0State0,
    Selector0State1,
    Selector1State0,
    Selector1State1,
    Selector2State1,
    Selector4State0,
    Selector4State1,
}

impl SketchPointClosure {
    pub fn selector(self) -> u64 {
        match self {
            Self::Selector0State0 | Self::Selector0State1 => 0,
            Self::Selector1State0 | Self::Selector1State1 => 1,
            Self::Selector2State1 => 2,
            Self::Selector4State0 | Self::Selector4State1 => 4,
        }
    }

    pub fn state(self) -> u8 {
        match self {
            Self::Selector0State0 | Self::Selector1State0 | Self::Selector4State0 => 0,
            Self::Selector0State1
            | Self::Selector1State1
            | Self::Selector2State1
            | Self::Selector4State1 => 1,
        }
    }

    pub fn from_pair(selector: u64, state: u8) -> Option<Self> {
        match (selector, state) {
            (0, 0) => Some(Self::Selector0State0),
            (0, 1) => Some(Self::Selector0State1),
            (1, 0) => Some(Self::Selector1State0),
            (1, 1) => Some(Self::Selector1State1),
            (2, 1) => Some(Self::Selector2State1),
            (4, 0) => Some(Self::Selector4State0),
            (4, 1) => Some(Self::Selector4State1),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct SketchPointClosureSerde {
    selector: u64,
    state: u8,
}

impl TryFrom<SketchPointClosureSerde> for SketchPointClosure {
    type Error = String;

    fn try_from(wire: SketchPointClosureSerde) -> Result<Self, Self::Error> {
        Self::from_pair(wire.selector, wire.state).ok_or_else(|| {
            format!(
                "sketch point closure selector {} state {} is not an admitted pair",
                wire.selector, wire.state
            )
        })
    }
}

impl From<SketchPointClosure> for SketchPointClosureSerde {
    fn from(closure: SketchPointClosure) -> Self {
        Self {
            selector: closure.selector(),
            state: closure.state(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchPointClosure10 {
    State0,
    State1,
}

impl SketchPointClosure10 {
    pub fn from_closure(closure: SketchPointClosure) -> Option<Self> {
        match closure {
            SketchPointClosure::Selector0State0 => Some(Self::State0),
            SketchPointClosure::Selector0State1 => Some(Self::State1),
            _ => None,
        }
    }

    fn to_closure(self) -> SketchPointClosure {
        match self {
            Self::State0 => SketchPointClosure::Selector0State0,
            Self::State1 => SketchPointClosure::Selector0State1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchPointClosure10Inline {
    Selector0State0,
    Selector0State1,
    Selector1State0,
    Selector2State1,
    Selector4State0,
}

impl SketchPointClosure10Inline {
    pub fn from_closure(closure: SketchPointClosure) -> Option<Self> {
        match closure {
            SketchPointClosure::Selector0State0 => Some(Self::Selector0State0),
            SketchPointClosure::Selector0State1 => Some(Self::Selector0State1),
            SketchPointClosure::Selector1State0 => Some(Self::Selector1State0),
            SketchPointClosure::Selector2State1 => Some(Self::Selector2State1),
            SketchPointClosure::Selector4State0 => Some(Self::Selector4State0),
            SketchPointClosure::Selector1State1 | SketchPointClosure::Selector4State1 => None,
        }
    }

    fn to_closure(self) -> SketchPointClosure {
        match self {
            Self::Selector0State0 => SketchPointClosure::Selector0State0,
            Self::Selector0State1 => SketchPointClosure::Selector0State1,
            Self::Selector1State0 => SketchPointClosure::Selector1State0,
            Self::Selector2State1 => SketchPointClosure::Selector2State1,
            Self::Selector4State0 => SketchPointClosure::Selector4State0,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum SketchPointRecordForm<T = f64> {
    /// Class version 0: one flag, two coordinates, and no persistent identity.
    Version0 { flag: bool },
    /// Class version 8: seven flags and an eight-zero closure lane.
    Version8 {
        persistent_id: std::num::NonZeroU64,
        flags: [bool; 7],
        depth: T,
    },
    /// Class version 10 with same-segment references and seven flags.
    Version10 {
        depth: T,
        persistent_id: std::num::NonZeroU64,
        flags: [bool; 7],
        closure: SketchPointClosure10,
    },
    /// Class version 10 with inline target-type GUIDs on its references.
    Version10InlineTyped {
        depth: T,
        trailing_reference: u32,
        persistent_id: std::num::NonZeroU64,
        flags: [bool; 7],
        closure: SketchPointClosure10Inline,
    },
    /// Class version 11 with same-segment references and eight flags.
    Version11 {
        depth: T,
        entity_genesis: Option<u64>,
        padded_paired_reference: bool,
        derived_type: bool,
        companion_prefix_present_zero: bool,
        persistent_id: std::num::NonZeroU64,
        flags: [bool; 8],
        closure: SketchPointClosure,
    },
    /// Class version 11 with inline target-type GUIDs on its references and eight flags.
    Version11InlineTyped {
        depth: T,
        entity_genesis: Option<u64>,
        trailing_reference: u32,
        companion_prefix_present_zero: bool,
        persistent_id: std::num::NonZeroU64,
        flags: [bool; 8],
        closure: SketchPointClosure,
    },
}

impl SketchPointRecordForm<f64> {
    pub fn version11(
        persistent_id: std::num::NonZeroU64,
        closure: SketchPointClosure,
        entity_genesis: Option<u64>,
        depth: f64,
    ) -> Self {
        Self::Version11 {
            depth,
            entity_genesis,
            padded_paired_reference: false,
            derived_type: false,
            companion_prefix_present_zero: false,
            persistent_id,
            flags: [false; 8],
            closure,
        }
    }
}

impl<T> SketchPointRecordForm<T> {
    fn try_map_depth<U, E>(
        self,
        mut map: impl FnMut(T) -> Result<U, E>,
    ) -> Result<SketchPointRecordForm<U>, E> {
        Ok(match self {
            Self::Version0 { flag } => SketchPointRecordForm::Version0 { flag },
            Self::Version8 {
                persistent_id,
                flags,
                depth: value,
            } => SketchPointRecordForm::Version8 {
                persistent_id,
                flags,
                depth: map(value)?,
            },
            Self::Version10 {
                persistent_id,
                flags,
                closure,
                depth: value,
            } => SketchPointRecordForm::Version10 {
                persistent_id,
                flags,
                closure,
                depth: map(value)?,
            },
            Self::Version10InlineTyped {
                persistent_id,
                flags,
                closure,
                trailing_reference,
                depth: value,
            } => SketchPointRecordForm::Version10InlineTyped {
                persistent_id,
                flags,
                closure,
                trailing_reference,
                depth: map(value)?,
            },
            Self::Version11 {
                persistent_id,
                flags,
                closure,
                entity_genesis,
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
                depth: value,
            } => SketchPointRecordForm::Version11 {
                persistent_id,
                flags,
                closure,
                entity_genesis,
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
                depth: map(value)?,
            },
            Self::Version11InlineTyped {
                persistent_id,
                flags,
                closure,
                entity_genesis,
                trailing_reference,
                companion_prefix_present_zero,
                depth: value,
            } => SketchPointRecordForm::Version11InlineTyped {
                persistent_id,
                flags,
                closure,
                entity_genesis,
                trailing_reference,
                companion_prefix_present_zero,
                depth: map(value)?,
            },
        })
    }
}

impl SketchPointRecordForm<f64> {
    fn try_checked(self) -> Result<SketchPointRecordForm<FiniteReal>, String> {
        self.try_map_depth(|value| {
            FiniteReal::new(value).ok_or_else(|| "sketch point depth must be finite".to_owned())
        })
    }
}

impl SketchPointRecordForm<FiniteReal> {
    pub fn into_raw(self) -> SketchPointRecordForm<f64> {
        match self.try_map_depth(|value| Ok::<f64, std::convert::Infallible>(value.get())) {
            Ok(form) => form,
            Err(never) => match never {},
        }
    }
}

impl<T: Copy + Into<f64>> SketchPointRecordForm<T> {
    fn versioned_header(&self) -> Option<(u32, f64, u64)> {
        match *self {
            Self::Version0 { .. } => None,
            Self::Version8 {
                depth,
                persistent_id,
                ..
            } => Some((8, depth.into(), persistent_id.get())),
            Self::Version10 {
                depth,
                persistent_id,
                ..
            }
            | Self::Version10InlineTyped {
                depth,
                persistent_id,
                ..
            } => Some((10, depth.into(), persistent_id.get())),
            Self::Version11 {
                depth,
                persistent_id,
                ..
            }
            | Self::Version11InlineTyped {
                depth,
                persistent_id,
                ..
            } => Some((11, depth.into(), persistent_id.get())),
        }
    }

    fn v11_fields(&self) -> Option<(Option<u64>, bool)> {
        match *self {
            Self::Version11 {
                entity_genesis,
                companion_prefix_present_zero,
                ..
            }
            | Self::Version11InlineTyped {
                entity_genesis,
                companion_prefix_present_zero,
                ..
            } => Some((entity_genesis, companion_prefix_present_zero)),
            Self::Version0 { .. }
            | Self::Version8 { .. }
            | Self::Version10 { .. }
            | Self::Version10InlineTyped { .. } => None,
        }
    }

    pub fn depth(&self) -> f64 {
        self.versioned_header().map_or(0.0, |(_, depth, _)| depth)
    }

    pub fn class_version(&self) -> u32 {
        self.versioned_header().map_or(0, |(version, _, _)| version)
    }

    fn companion_prefix_present_zero(&self) -> bool {
        self.v11_fields().is_some_and(|(_, present)| present)
    }

    pub fn with_companion_prefix_present_zero(self, present_zero: bool) -> Option<Self> {
        match self {
            Self::Version11 {
                depth,
                entity_genesis,
                padded_paired_reference,
                derived_type,
                persistent_id,
                flags,
                closure,
                ..
            } => Some(Self::Version11 {
                depth,
                entity_genesis,
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero: present_zero,
                persistent_id,
                flags,
                closure,
            }),
            Self::Version11InlineTyped {
                depth,
                entity_genesis,
                trailing_reference,
                persistent_id,
                flags,
                closure,
                ..
            } => Some(Self::Version11InlineTyped {
                depth,
                entity_genesis,
                trailing_reference,
                companion_prefix_present_zero: present_zero,
                persistent_id,
                flags,
                closure,
            }),
            other => (!present_zero).then_some(other),
        }
    }

    pub fn uses_inline_typed_references(&self) -> bool {
        matches!(
            self,
            Self::Version10InlineTyped { .. } | Self::Version11InlineTyped { .. }
        )
    }

    pub fn persistent_id(&self) -> Option<u64> {
        self.versioned_header().map(|(_, _, id)| id)
    }

    fn stored_flags(&self) -> &[bool] {
        match self {
            Self::Version0 { flag, .. } => std::slice::from_ref(flag),
            Self::Version8 { flags, .. }
            | Self::Version10 { flags, .. }
            | Self::Version10InlineTyped { flags, .. } => flags,
            Self::Version11 { flags, .. } | Self::Version11InlineTyped { flags, .. } => flags,
        }
    }

    pub fn flags(&self) -> [u8; 8] {
        let mut flags = [0; 8];
        for (flag, &stored) in flags.iter_mut().zip(self.stored_flags()) {
            *flag = u8::from(stored);
        }
        flags
    }

    pub fn closure(&self) -> Option<SketchPointClosure> {
        match *self {
            Self::Version0 { .. } => None,
            Self::Version8 { .. } => Some(SketchPointClosure::Selector0State0),
            Self::Version10 { closure, .. } => Some(closure.to_closure()),
            Self::Version10InlineTyped { closure, .. } => Some(closure.to_closure()),
            Self::Version11 { closure, .. } | Self::Version11InlineTyped { closure, .. } => {
                Some(closure)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SketchPointCompanionReferenceEncoding {
    SameSegment,
    InlineTyped,
}

impl SketchPointCompanionReferenceEncoding {
    pub fn for_form(form: &SketchPointRecordForm) -> Self {
        if form.uses_inline_typed_references() {
            Self::InlineTyped
        } else {
            Self::SameSegment
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SketchPointCompanion {
    pub incident_curves: Vec<u32>,
}

impl SketchPointCompanion {
    fn validate(&self) -> Result<(), String> {
        let unique: std::collections::HashSet<_> = self.incident_curves.iter().collect();
        if unique.len() != self.incident_curves.len() {
            return Err("sketch point companion.incident_curves must be distinct".into());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SketchPointCompanionRef<'a> {
    pub prefix_present_zero: bool,
    pub incident_curves: &'a [u32],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct SketchPointCompanionWire {
    #[serde(default)]
    incident_curves: Vec<u32>,
}

fn sketch_point_flags_are_zero<T: AsRef<[u8]>>(flags: &T) -> bool {
    flags.as_ref().iter().all(|flag| *flag == 0)
}

/// One point in a Fusion sketch coordinate system.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SketchPointSerde")]
pub struct SketchPoint {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Index of this point record within the `BulkStream` tree.
    pub record_index: u32,
    /// Resolved owning-sketch reference from a direct backlink, typed relation,
    /// or sketch-container member run.
    pub owner_reference: Option<u32>,
    /// Record index of the sketch geometry group that the direct owner backlink names.
    pub geometry_group: Option<u32>,
    /// Source per-file dynamic three-digit ASCII class tag naming this point's record type.
    pub class_tag: DesignClassTag,
    /// Byte offset of this record within its Design `BulkStream`.
    pub byte_offset: u64,
    /// Byte offset of the first coordinate relative to the record start.
    pub coordinate_offset: u32,
    /// Serialized point-record member sequence, identity, flags, and closure.
    record_form: SketchPointRecordForm<FiniteReal>,
    companion: SketchPointCompanion,
    /// Record index of the paired reverse curve-incidence companion.
    pub paired_reference: u32,
    /// First two sketch coordinates in millimetres.
    coordinates: FinitePoint2,
}

impl Serialize for SketchPoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct CompanionRef<'a> {
            incident_curves: &'a [u32],
        }
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            record_index: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            owner_reference: Option<u32>,
            #[serde(skip_serializing_if = "Option::is_none")]
            geometry_group: Option<u32>,
            class_tag: &'a str,
            byte_offset: u64,
            coordinate_offset: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            entity_genesis: Option<u64>,
            record_form: SketchPointRecordFormSerde,
            #[serde(skip_serializing_if = "Option::is_none")]
            persistent_id: Option<u64>,
            paired_reference: u32,
            #[serde(skip_serializing_if = "sketch_point_flags_are_zero")]
            flags: NativeBytes<[u8; 8]>,
            coordinates: Point2,
            depth: f64,
            #[serde(skip_serializing_if = "Option::is_none")]
            closure: Option<SketchPointClosureSerde>,
            companion: CompanionRef<'a>,
        }
        let record_form = match self.record_form {
            SketchPointRecordForm::Version0 { .. } => SketchPointRecordFormSerde::Version0,
            SketchPointRecordForm::Version8 { .. } => SketchPointRecordFormSerde::Version8,
            SketchPointRecordForm::Version10 { .. } => SketchPointRecordFormSerde::Version10,
            SketchPointRecordForm::Version10InlineTyped {
                trailing_reference, ..
            } => SketchPointRecordFormSerde::Version10InlineTyped { trailing_reference },
            SketchPointRecordForm::Version11 {
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
                ..
            } => SketchPointRecordFormSerde::Version11 {
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
            },
            SketchPointRecordForm::Version11InlineTyped {
                trailing_reference,
                companion_prefix_present_zero,
                ..
            } => SketchPointRecordFormSerde::Version11InlineTyped {
                trailing_reference,
                companion_prefix_present_zero,
            },
        };
        WireRef {
            id: &self.id,
            record_index: self.record_index,
            owner_reference: self.owner_reference,
            geometry_group: self.geometry_group,
            class_tag: self.class_tag.as_str(),
            byte_offset: self.byte_offset,
            coordinate_offset: self.coordinate_offset,
            entity_genesis: self.entity_genesis(),
            record_form,
            persistent_id: self.persistent_id(),
            paired_reference: self.paired_reference,
            flags: (self.flags()).into(),
            coordinates: self.coordinates.get(),
            depth: self.depth(),
            closure: self.closure().map(SketchPointClosureSerde::from),
            companion: CompanionRef {
                incident_curves: &self.companion.incident_curves,
            },
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone)]
pub struct SketchPointDraft {
    pub id: String,
    pub record_index: u32,
    pub owner_reference: Option<u32>,
    pub geometry_group: Option<u32>,
    pub class_tag: DesignClassTag,
    pub byte_offset: u64,
    pub coordinate_offset: u32,
    pub record_form: SketchPointRecordForm,
    pub companion: SketchPointCompanion,
    pub paired_reference: u32,
    pub coordinates: Point2,
}

impl TryFrom<SketchPointDraft> for SketchPoint {
    type Error = String;
    fn try_from(draft: SketchPointDraft) -> Result<Self, Self::Error> {
        let coordinates = FinitePoint2::new(draft.coordinates)
            .ok_or_else(|| "sketch point coordinates must be finite".to_owned())?;
        let record_form = draft.record_form.clone().try_checked()?;
        draft.companion.validate()?;
        Ok(Self::from_validated(draft, coordinates, record_form))
    }
}

impl SketchPoint {
    fn from_validated(
        draft: SketchPointDraft,
        coordinates: FinitePoint2,
        record_form: SketchPointRecordForm<FiniteReal>,
    ) -> Self {
        Self {
            id: draft.id,
            record_index: draft.record_index,
            owner_reference: draft.owner_reference,
            geometry_group: draft.geometry_group,
            class_tag: draft.class_tag,
            byte_offset: draft.byte_offset,
            coordinate_offset: draft.coordinate_offset,
            record_form,
            companion: draft.companion,
            paired_reference: draft.paired_reference,
            coordinates,
        }
    }
}

/// The curves of a document by record index.
pub fn curves_by_record(curves: &[SketchCurveIdentity]) -> HashMap<u32, Vec<&SketchCurveIdentity>> {
    let mut by_record = HashMap::<_, Vec<_>>::new();
    for curve in curves {
        by_record.entry(curve.record_index).or_default().push(curve);
    }
    by_record
}

impl SketchPoint {
    /// `curves` comes from [`curves_by_record`].
    pub fn validate_for_write(
        &self,
        curves: &HashMap<u32, Vec<&SketchCurveIdentity>>,
    ) -> Result<(), String> {
        const CENTER_RELATIVE_TOLERANCE: f64 = 1e-7;
        let flags = self.flags();
        if self.record_form.class_version() == 0 {
            return Ok(());
        }
        if flags[2] != 0 {
            return Err("sketch point reserved flag lane 2 must be zero".into());
        }
        let coordinates = self.coordinates();
        let position = [coordinates.u, coordinates.v, self.depth()];
        if flags[5] != 0 && (flags[3] == 0 || position.iter().any(|value| *value != 0.0)) {
            return Err("sketch point flag lane 5 requires lane 3 and zero coordinates".into());
        }
        if flags[7] == 0 {
            return Ok(());
        }
        if self.record_form.class_version() != 11
            || self.closure() != Some(SketchPointClosure::Selector0State1)
            || self.companion.incident_curves.len() != 1
        {
            return Err("sketch point flag lane 7 requires version 11, closure (0,1), and one incident curve".into());
        }
        let stream = self.id.rsplit_once(':').map(|(prefix, _)| prefix);
        let mut incident = curves
            .get(&self.companion.incident_curves[0])
            .into_iter()
            .flatten()
            .filter(|curve| curve.id.rsplit_once(':').map(|(prefix, _)| prefix) == stream);
        let curve = incident.next().ok_or_else(|| {
            "sketch point flag lane 7 has no matching incident circular curve".to_owned()
        })?;
        if incident.next().is_some() {
            return Err("sketch point flag lane 7 has an ambiguous incident curve".into());
        }
        let Some(SketchCurveGeometry::Arc { center, .. }) = &curve.geometry else {
            return Err("sketch point flag lane 7 requires an incident circular curve".into());
        };
        let center = center.as_raw();
        let expected = [center.x, center.y, center.z];
        if position.iter().zip(expected).any(|(actual, expected)| {
            (actual - expected).abs()
                > CENTER_RELATIVE_TOLERANCE * (1.0 + actual.abs().max(expected.abs()))
        }) {
            return Err("sketch point flag lane 7 requires the incident circular center".into());
        }
        Ok(())
    }

    pub fn coordinates(&self) -> Point2 {
        self.coordinates.get()
    }
    pub fn record_form(&self) -> &SketchPointRecordForm<FiniteReal> {
        &self.record_form
    }
    pub fn try_set_coordinates(&mut self, coordinates: Point2) -> Result<(), String> {
        self.coordinates = FinitePoint2::new(coordinates)
            .ok_or_else(|| "sketch point coordinates must be finite".to_owned())?;
        Ok(())
    }
    pub fn try_set_record_form(
        &mut self,
        record_form: SketchPointRecordForm,
    ) -> Result<(), String> {
        self.record_form = record_form.try_checked()?;
        Ok(())
    }

    pub fn try_set_companion(&mut self, companion: SketchPointCompanion) -> Result<(), String> {
        companion.validate()?;
        self.companion = companion;
        Ok(())
    }
    pub fn companion(&self) -> SketchPointCompanionRef<'_> {
        SketchPointCompanionRef {
            prefix_present_zero: self.record_form.companion_prefix_present_zero(),
            incident_curves: &self.companion.incident_curves,
        }
    }

    pub fn depth(&self) -> f64 {
        self.record_form.depth()
    }

    pub fn entity_genesis(&self) -> Option<u64> {
        self.record_form
            .v11_fields()
            .and_then(|(genesis, _)| genesis)
    }

    pub fn persistent_id(&self) -> Option<u64> {
        self.record_form.persistent_id()
    }

    pub fn stored_flags(&self) -> &[bool] {
        self.record_form.stored_flags()
    }

    pub fn flags(&self) -> [u8; 8] {
        self.record_form.flags()
    }

    pub fn closure(&self) -> Option<SketchPointClosure> {
        self.record_form.closure()
    }

    /// Whether the point has the form of a fixed point: a sketch point, not a
    /// derived one, of class version 11 with same-segment references,
    /// `EntityGenesis` `2`, no zero bytes after the repeated companion
    /// reference, a companion without the present-zero prefix, closure
    /// `(2,1)`, lane 3 set, and lanes 4 and 5 clear.
    pub fn fixed_form(&self) -> bool {
        matches!(
            self.record_form,
            SketchPointRecordForm::Version11 {
                flags,
                closure: SketchPointClosure::Selector2State1,
                entity_genesis: Some(2),
                padded_paired_reference: false,
                derived_type: false,
                companion_prefix_present_zero: false,
                ..
            } if flags[3] && !flags[4] && !flags[5]
        )
    }

    pub fn fixed_lane_outside_form(&self) -> bool {
        let flags = self.stored_flags();
        flags.get(3) == Some(&true) && flags.get(5) != Some(&true) && !self.fixed_form()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SketchPointRecordFormSerde {
    Version0,
    Version8,
    Version10,
    Version10InlineTyped {
        trailing_reference: u32,
    },
    Version11 {
        padded_paired_reference: bool,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        derived_type: bool,
        #[serde(default)]
        companion_prefix_present_zero: bool,
    },
    Version11InlineTyped {
        trailing_reference: u32,
        #[serde(default)]
        companion_prefix_present_zero: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct SketchPointSerde {
    id: String,
    record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_reference"
    )]
    owner_reference: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_geometry_group"
    )]
    geometry_group: Option<u32>,
    class_tag: String,
    byte_offset: u64,
    coordinate_offset: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_genesis"
    )]
    entity_genesis: Option<u64>,
    #[serde(default)]
    record_form: SketchPointRecordFormSerde,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_persistent_id"
    )]
    persistent_id: Option<u64>,
    paired_reference: u32,
    #[serde(default, skip_serializing_if = "sketch_point_flags_are_zero")]
    flags: NativeBytes<[u8; 8]>,
    coordinates: Point2,
    #[serde(default)]
    pub(super) depth: f64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_closure"
    )]
    closure: Option<SketchPointClosureSerde>,
    companion: SketchPointCompanionWire,
}

impl Default for SketchPointRecordFormSerde {
    fn default() -> Self {
        Self::Version11 {
            padded_paired_reference: false,
            derived_type: false,
            companion_prefix_present_zero: false,
        }
    }
}

fn seven_flags(flags: [bool; 8]) -> Result<[bool; 7], String> {
    if flags[7] {
        return Err("sketch point flags beyond the form width must be zero".into());
    }
    let mut dest = [false; 7];
    dest.copy_from_slice(&flags[..7]);
    Ok(dest)
}

impl TryFrom<SketchPointSerde> for SketchPoint {
    type Error = String;

    fn try_from(wire: SketchPointSerde) -> Result<Self, Self::Error> {
        if wire.flags.iter().any(|flag| *flag > 1) {
            return Err("sketch point flags must be zero or one".into());
        }
        if wire.entity_genesis.is_some()
            && !matches!(
                wire.record_form,
                SketchPointRecordFormSerde::Version11 { .. }
                    | SketchPointRecordFormSerde::Version11InlineTyped { .. }
            )
        {
            return Err("sketch point entity_genesis requires version 11".into());
        }
        if matches!(wire.record_form, SketchPointRecordFormSerde::Version0) && wire.depth != 0.0 {
            return Err("sketch point depth must be zero for version 0".into());
        }
        let flags = wire.flags.map(|flag| flag == 1);
        let closure = wire.closure.map(SketchPointClosure::try_from).transpose()?;
        let persistent_id = wire
            .persistent_id
            .map(|value| std::num::NonZeroU64::new(value).ok_or("persistent_id must be nonzero"))
            .transpose()?;
        let record_form = match (wire.record_form, persistent_id, closure) {
            (SketchPointRecordFormSerde::Version0, None, None) => {
                SketchPointRecordForm::Version0 { flag: flags[0] }
            }
            (
                SketchPointRecordFormSerde::Version8,
                Some(persistent_id),
                Some(SketchPointClosure::Selector0State0),
            ) => SketchPointRecordForm::Version8 {
                depth: wire.depth,
                persistent_id,
                flags: seven_flags(flags)?,
            },
            (SketchPointRecordFormSerde::Version10, Some(persistent_id), Some(closure)) => {
                SketchPointRecordForm::Version10 {
                    depth: wire.depth,
                    persistent_id,
                    flags: seven_flags(flags)?,
                    closure: SketchPointClosure10::from_closure(closure).ok_or_else(|| {
                        "sketch point version-10 closure must be selector 0 with state 0 or 1"
                            .to_string()
                    })?,
                }
            }
            (
                SketchPointRecordFormSerde::Version10InlineTyped { trailing_reference },
                Some(persistent_id),
                Some(closure),
            ) => SketchPointRecordForm::Version10InlineTyped {
                depth: wire.depth,
                trailing_reference,
                persistent_id,
                flags: seven_flags(flags)?,
                closure: SketchPointClosure10Inline::from_closure(closure).ok_or_else(|| {
                    "sketch point version-10 inline closure must be (0,0), (0,1), (1,0), (2,1), or (4,0)"
                        .to_string()
                })?,
            },
            (
                SketchPointRecordFormSerde::Version11 {
                    padded_paired_reference,
                    derived_type,
                    companion_prefix_present_zero,
                },
                Some(persistent_id),
                Some(closure),
            ) => SketchPointRecordForm::Version11 {
                depth: wire.depth,
                entity_genesis: wire.entity_genesis,
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
                persistent_id,
                flags,
                closure,
            },
            (
                SketchPointRecordFormSerde::Version11InlineTyped {
                    trailing_reference,
                    companion_prefix_present_zero,
                },
                Some(persistent_id),
                Some(closure),
            ) => SketchPointRecordForm::Version11InlineTyped {
                depth: wire.depth,
                entity_genesis: wire.entity_genesis,
                trailing_reference,
                companion_prefix_present_zero,
                persistent_id,
                flags,
                closure,
            },
            _ => {
                return Err(
                    "sketch point record_form disagrees with persistent_id or closure".into(),
                );
            }
        };
        if matches!(record_form, SketchPointRecordForm::Version0 { .. })
            && wire.flags[1..].iter().any(|flag| *flag != 0)
        {
            return Err("sketch point flags beyond the form width must be zero".into());
        }
        let companion = SketchPointCompanion {
            incident_curves: wire.companion.incident_curves,
        };
        Self::try_from(SketchPointDraft {
            id: wire.id,
            record_index: wire.record_index,
            owner_reference: wire.owner_reference,
            geometry_group: wire.geometry_group,
            class_tag: wire.class_tag.try_into()?,
            byte_offset: wire.byte_offset,
            coordinate_offset: wire.coordinate_offset,
            record_form,
            companion,
            paired_reference: wire.paired_reference,
            coordinates: wire.coordinates,
        })
    }
}

#[cfg(test)]
impl From<SketchPoint> for SketchPointSerde {
    fn from(point: SketchPoint) -> Self {
        let depth = point.depth();
        let entity_genesis = point.entity_genesis();
        let persistent_id = point.persistent_id();
        let flags = point.flags();
        let closure = point.closure().map(SketchPointClosureSerde::from);
        let record_form = match point.record_form {
            SketchPointRecordForm::Version0 { .. } => SketchPointRecordFormSerde::Version0,
            SketchPointRecordForm::Version8 { .. } => SketchPointRecordFormSerde::Version8,
            SketchPointRecordForm::Version10 { .. } => SketchPointRecordFormSerde::Version10,
            SketchPointRecordForm::Version10InlineTyped {
                trailing_reference, ..
            } => SketchPointRecordFormSerde::Version10InlineTyped { trailing_reference },
            SketchPointRecordForm::Version11 {
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
                ..
            } => SketchPointRecordFormSerde::Version11 {
                padded_paired_reference,
                derived_type,
                companion_prefix_present_zero,
            },
            SketchPointRecordForm::Version11InlineTyped {
                trailing_reference,
                companion_prefix_present_zero,
                ..
            } => SketchPointRecordFormSerde::Version11InlineTyped {
                trailing_reference,
                companion_prefix_present_zero,
            },
        };
        let companion = SketchPointCompanionWire {
            incident_curves: point.companion.incident_curves,
        };
        Self {
            id: point.id,
            record_index: point.record_index,
            owner_reference: point.owner_reference,
            geometry_group: point.geometry_group,
            class_tag: point.class_tag.into(),
            byte_offset: point.byte_offset,
            coordinate_offset: point.coordinate_offset,
            entity_genesis,
            record_form,
            persistent_id,
            paired_reference: point.paired_reference,
            flags: (flags).into(),
            coordinates: point.coordinates.get(),
            depth,
            closure,
            companion,
        }
    }
}

/// Persistent identity pair attached to one source sketch-curve record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchCurveIdentity {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Index of this identity record within the `BulkStream` tree.
    pub record_index: u32,
    /// Resolved owning-sketch reference from a direct backlink, typed relation,
    /// or sketch-container member run.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_reference"
    )]
    pub owner_reference: Option<u32>,
    /// Record index of the sketch geometry group that the direct owner backlink names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_geometry_group"
    )]
    pub geometry_group: Option<u32>,
    /// Source per-file dynamic three-digit ASCII class tag naming this record's type.
    pub class_tag: DesignClassTag,
    /// Byte offset of this record within its Design `BulkStream`.
    pub byte_offset: u64,
    /// Byte offset of the fixed analytic geometry payload relative to the record start.
    pub geometry_offset: u32,
    /// Optional `EntityGenesis` origin bitfield carried ahead of the curve identities.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_genesis"
    )]
    pub entity_genesis: Option<u64>,
    /// Primary persistent identifier of the source sketch curve.
    pub primary_id: std::num::NonZeroU64,
    /// Secondary persistent identifier of the source sketch curve (e.g. its
    /// complementary endpoint or paired-curve identity).
    pub secondary_id: u64,
    /// Exact analytic geometry carried by this sketch-curve record, when the
    /// decoder recovered one; `None` when the geometry subtype was not decoded.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_geometry"
    )]
    pub geometry: Option<SketchCurveGeometry>,
    /// Raw z components of a compact planar line's start, displacement, and
    /// direction when at least one is nonzero floating-point noise that the
    /// projection reads as zero.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_planar_z_noise"
    )]
    pub planar_z_noise: Option<[f64; 3]>,
    /// Fourth opaque byte of the planar analytic tail. Value `1` marks a
    /// curve that a counted region member list does not name.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tail_marker"
    )]
    pub tail_marker: Option<u8>,
    /// Whether the analytic tail marks the curve as construction geometry.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_construction"
    )]
    pub construction: Option<bool>,
    /// The fixed byte of the sketch-curve base members, for a circular curve
    /// or a line that stores a unit auxiliary normal.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_fixed"
    )]
    pub fixed: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchGeometryGroup {
    pub id: String,
    pub record_index: u32,
    pub byte_offset: u64,
    pub ordinal: u32,
    pub members: Vec<u32>,
    pub sketch_reference: u32,
}

cadmpeg_core::named_optional_field!(deserialize_brep_source, String, "brep_source");
cadmpeg_core::named_optional_field!(
    deserialize_resolved_source,
    SketchDerivationResolvedSource,
    "resolved_source"
);
cadmpeg_core::named_optional_field!(
    deserialize_assumed_source,
    SketchDerivationAssumedSource,
    "assumed_source"
);

cadmpeg_core::named_optional_field!(
    deserialize_resolved_sketch_source,
    SketchDerivationSketchSource,
    "resolved_sketch_source"
);

cadmpeg_core::named_optional_field!(
    deserialize_datum_source,
    SketchDerivationDatumSource,
    "datum_source"
);

cadmpeg_core::named_optional_field!(
    deserialize_source_places,
    SketchDerivationPlaces,
    "source_places"
);

/// The construction or origin entity that a direct persistent selection of a
/// sketch derivation names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchDerivationDatumSource {
    /// The member record index in the derivation's source selection group.
    pub member_record_index: u32,
    /// The record of the entity in the same Design stream.
    pub entity_record_index: u32,
}

/// The B-rep entity kind proved for a sketch derivation recipe or body source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchDerivationEntityKind {
    Body,
    Face,
    Edge,
    Vertex,
}

/// The earlier-sketch entity kind proved for a direct persistent sketch
/// derivation source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SketchDerivationSketchEntityKind {
    Point,
    Curve,
}

/// One earlier-sketch point or curve uniquely proved for a `5A1BF548` direct
/// persistent selection member of a sketch derivation source selection group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchDerivationSketchSource {
    /// The member record index in the derivation's source selection group.
    pub member_record_index: u32,
    /// Whether the target is a sketch point or a sketch curve.
    pub entity_kind: SketchDerivationSketchEntityKind,
    /// Native record identity of the proved `SketchPoint` or `SketchCurveIdentity`.
    pub record_id: String,
    /// Owning sketch scope record index in the same Design stream.
    pub owner_sketch_reference: u32,
}

/// One B-rep entity uniquely proved in a sketch's entering history state
/// for a recipe or whole-body member of a sketch derivation source selection group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchDerivationResolvedSource {
    /// The member record index in the derivation's source selection group.
    pub member_record_index: u32,
    /// The ASM history state ID of the last preceding feature in timeline order.
    pub state_id: i64,
    /// Optional BREP source path of the matched ASM history.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_brep_source"
    )]
    pub brep_source: Option<String>,
    /// Entity kind (`body`, `face`, `edge`, or `vertex`).
    pub entity_kind: SketchDerivationEntityKind,
    /// The ASM historical slot uniquely matched in the entering state.
    pub slot: i64,
    /// Whether the selection does not settle the matched history and state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub history_assumed: bool,
    /// Whether the recipe binds several entities, and this is the one that
    /// carries every persistent name of the recipe.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub every_name: bool,
}

/// The entity that the solved results of a derivation select, and the
/// occurrence placement records whose component must be in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SketchDerivationAssumedSource {
    pub source: SketchDerivationResolvedSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub occurrence_records: Vec<u32>,
    /// Whether the source is a face of the first operand of the recipe, and the
    /// solved results do not rule out a face of another operand.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub of_first_operand: bool,
}

/// The components of a sketch derivation at the pick.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SketchDerivationPlaces {
    /// The component of the Sketch.
    pub own: DesignOccurrencePlace,
    /// The component that holds the source.
    pub source: DesignOccurrencePlace,
    /// Whether no member context names the component that holds the source.
    pub assumed: bool,
}

/// One sketch derivation record: a projection, inclusion or intersection of
/// model geometry into a sketch, and the sketch records it made.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SketchDerivation {
    pub id: String,
    pub record_index: u32,
    pub byte_offset: u64,
    /// The class version of the record type.
    pub version: u32,
    /// The projection flag: `0` copies the source unprojected.
    pub projected: bool,
    /// The kind word, which names what the source picks.
    pub kind: u32,
    pub sketch_reference: u32,
    /// The selection record of the model entities that the record derives.
    pub source_reference: u32,
    /// The sketch point and curve records that the record made, in stored
    /// order. `None` is an entry that names no record.
    pub results: Vec<Option<u32>>,
    /// The B-rep entity uniquely proved in the sketch's entering history state
    /// when the source selection group holds a recipe or whole-body member
    /// that resolves cleanly.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_source"
    )]
    pub resolved_source: Option<SketchDerivationResolvedSource>,
    /// The earlier-sketch point or curve uniquely proved when the source
    /// selection group holds a direct persistent selection member whose
    /// `EntityTracking` carrier names a strictly preceding sketch entity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_sketch_source"
    )]
    pub resolved_sketch_source: Option<SketchDerivationSketchSource>,
    /// The record of the Design stream that the identity of the member names,
    /// where the decoder proves no earlier-sketch source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_datum_source"
    )]
    pub datum_source: Option<SketchDerivationDatumSource>,
    /// Candidate B-rep entities matched across distinct preceding sibling
    /// histories when the primary entering state held no match and no
    /// auxiliary locator carries a transform placement. `state_picks` binds a
    /// candidate only when exactly one is uniquely live in the sketch's
    /// entering evaluation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sibling_candidates: Vec<SketchDerivationResolvedSource>,
    /// Single-level occurrence placement record indices (`CE2913AA`) referenced
    /// by compact `2E3AC990` -> `549FBB80` auxiliary locators on a `2CA5A1CD`
    /// group, used by `state_picks` to filter `sibling_candidates` to the
    /// referenced component's B-rep history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sibling_occurrence_records: Vec<u32>,
    /// The entity that the solved results select where the source selection
    /// group names no single entity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_assumed_source"
    )]
    pub assumed_source: Option<SketchDerivationAssumedSource>,
    /// The two components that the source selection group names, where the
    /// source is an entity of the second one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_source_places"
    )]
    pub source_places: Option<SketchDerivationPlaces>,
}

impl SketchDerivation {
    pub fn projects_onto_sketch_plane(&self) -> bool {
        self.projected && matches!(self.kind, 1 | 3)
    }
}

/// One persistent tensor-product surface owned by a spatial Fusion sketch.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SketchSurfaceWire")]
pub struct SketchSurface {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Index of this surface record within the `BulkStream` tree.
    pub record_index: u32,
    /// Owning sketch entity derived from relations using this surface.
    pub owner_reference: Option<u32>,
    /// Source per-file dynamic three-digit ASCII class tag.
    pub class_tag: DesignClassTag,
    /// Byte offset of this record within its Design `BulkStream`.
    pub byte_offset: u64,
    /// Optional `EntityGenesis` origin bitfield carried ahead of the surface identity.
    pub entity_genesis: Option<u64>,
    /// Persistent Fusion identifier for the sketch surface.
    pub persistent_id: std::num::NonZeroU64,
    /// Admitted tensor-product geometry.
    pub geometry: SketchSurfaceGeometry,
}

impl Serialize for SketchSurface {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct WireRef<'a> {
            id: &'a str,
            record_index: u32,
            #[serde(skip_serializing_if = "Option::is_none")]
            owner_reference: Option<u32>,
            class_tag: &'a DesignClassTag,
            byte_offset: u64,
            #[serde(skip_serializing_if = "Option::is_none")]
            entity_genesis: Option<u64>,
            persistent_id: std::num::NonZeroU64,
            u_degree: u32,
            v_degree: u32,
            u_knots: SliceColumn<'a, FiniteReal, f64>,
            v_knots: SliceColumn<'a, FiniteReal, f64>,
            control_points:
                SliceColumn<'a, Vec<FinitePoint3>, SliceColumn<'a, FinitePoint3, Point3>>,
        }
        WireRef {
            id: &self.id,
            record_index: self.record_index,
            owner_reference: self.owner_reference,
            class_tag: &self.class_tag,
            byte_offset: self.byte_offset,
            entity_genesis: self.entity_genesis,
            persistent_id: self.persistent_id,
            u_degree: self.geometry.u_degree.get(),
            v_degree: self.geometry.v_degree.get(),
            u_knots: SliceColumn::new(&self.geometry.u_knots, |knot| knot.get()),
            v_knots: SliceColumn::new(&self.geometry.v_knots, |knot| knot.get()),
            control_points: SliceColumn::new(&self.geometry.control_points, |row| {
                SliceColumn::new(row, |point| point.get())
            }),
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SketchSurfaceGeometry {
    pub u_degree: std::num::NonZeroU32,
    pub v_degree: std::num::NonZeroU32,
    pub u_knots: Vec<FiniteReal>,
    pub v_knots: Vec<FiniteReal>,
    pub control_points: Vec<Vec<FinitePoint3>>,
}

/// Whether adjacent knots never decrease. A NaN pair fails this predicate.
fn knots_nondecreasing(knots: &[f64]) -> bool {
    knots.windows(2).all(|pair| pair[0] <= pair[1])
}

impl SketchSurfaceGeometry {
    pub fn from_parts(
        u_degree: u32,
        v_degree: u32,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        control_points: Vec<Vec<Point3>>,
    ) -> Result<Self, String> {
        let control_points = control_points
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|point| {
                        FinitePoint3::new(point).ok_or("surface point is not finite".into())
                    })
                    .collect::<Result<Vec<_>, String>>()
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::from_checked_parts(u_degree, v_degree, u_knots, v_knots, control_points)
            .map_err(ToString::to_string)
    }

    pub fn from_checked_parts(
        u_degree: u32,
        v_degree: u32,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        control_points: Vec<Vec<FinitePoint3>>,
    ) -> Result<Self, &'static str> {
        let u_degree = std::num::NonZeroU32::new(u_degree).ok_or("surface u_degree is zero")?;
        let v_degree = std::num::NonZeroU32::new(v_degree).ok_or("surface v_degree is zero")?;
        let row_count = control_points.len();
        let column_count = control_points.first().map_or(0, Vec::len);
        let point_count = row_count
            .checked_mul(column_count)
            .ok_or("surface control grid exceeds address space")?;
        if row_count == 0 || column_count == 0 || point_count > 100_000 {
            return Err("surface control grid must be nonempty and rectangular");
        }
        for row in &control_points {
            if row.len() != column_count {
                return Err("surface control grid must be nonempty and rectangular");
            }
        }
        let expected_u_knots = row_count
            .checked_add(
                usize::try_from(u_degree.get())
                    .map_err(|_| "surface u_degree exceeds address space")?,
            )
            .and_then(|count| count.checked_add(1))
            .ok_or("surface u knot count overflows")?;
        let expected_v_knots = column_count
            .checked_add(
                usize::try_from(v_degree.get())
                    .map_err(|_| "surface v_degree exceeds address space")?,
            )
            .and_then(|count| count.checked_add(1))
            .ok_or("surface v knot count overflows")?;
        if u_knots.len() != expected_u_knots || v_knots.len() != expected_v_knots {
            return Err("surface knot counts disagree with degrees and grid");
        }
        if !knots_nondecreasing(&u_knots) || !knots_nondecreasing(&v_knots) {
            return Err("surface knots must be nondecreasing");
        }
        let mut finite_u_knots = Vec::new();
        for value in u_knots {
            finite_u_knots.push(FiniteReal::new(value).ok_or("surface u knot is not finite")?);
        }
        let mut finite_v_knots = Vec::new();
        for value in v_knots {
            finite_v_knots.push(FiniteReal::new(value).ok_or("surface v knot is not finite")?);
        }
        Ok(Self {
            u_degree,
            v_degree,
            u_knots: finite_u_knots,
            v_knots: finite_v_knots,
            control_points,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SketchSurfaceWire {
    id: String,
    record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_reference"
    )]
    owner_reference: Option<u32>,
    class_tag: DesignClassTag,
    byte_offset: u64,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entity_genesis"
    )]
    entity_genesis: Option<u64>,
    persistent_id: std::num::NonZeroU64,
    u_degree: u32,
    v_degree: u32,
    u_knots: Vec<f64>,
    v_knots: Vec<f64>,
    control_points: Vec<Vec<Point3>>,
}

impl TryFrom<SketchSurfaceWire> for SketchSurface {
    type Error = String;

    fn try_from(wire: SketchSurfaceWire) -> Result<Self, Self::Error> {
        Ok(Self {
            id: wire.id,
            record_index: wire.record_index,
            owner_reference: wire.owner_reference,
            class_tag: wire.class_tag,
            byte_offset: wire.byte_offset,
            entity_genesis: wire.entity_genesis,
            persistent_id: wire.persistent_id,
            geometry: SketchSurfaceGeometry::from_parts(
                wire.u_degree,
                wire.v_degree,
                wire.u_knots,
                wire.v_knots,
                wire.control_points,
            )?,
        })
    }
}

#[cfg(test)]
impl From<SketchSurface> for SketchSurfaceWire {
    fn from(surface: SketchSurface) -> Self {
        Self {
            id: surface.id,
            record_index: surface.record_index,
            owner_reference: surface.owner_reference,
            class_tag: surface.class_tag,
            byte_offset: surface.byte_offset,
            entity_genesis: surface.entity_genesis,
            persistent_id: surface.persistent_id,
            u_degree: surface.geometry.u_degree.get(),
            v_degree: surface.geometry.v_degree.get(),
            u_knots: surface
                .geometry
                .u_knots
                .into_iter()
                .map(FiniteReal::get)
                .collect(),
            v_knots: surface
                .geometry
                .v_knots
                .into_iter()
                .map(FiniteReal::get)
                .collect(),
            control_points: surface
                .geometry
                .control_points
                .into_iter()
                .map(|row| row.into_iter().map(FinitePoint3::get).collect())
                .collect(),
        }
    }
}

/// Exact analytic geometry carried by a source sketch-curve record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "SketchCurveGeometryWire")]
pub enum SketchCurveGeometry {
    /// A straight line segment.
    Line {
        /// Start point in sketch space, millimetres.
        start: FinitePoint3,
        /// End point in sketch space, millimetres.
        end: FinitePoint3,
        /// Direction from `start` to `end`; the decoder stores it at unit length.
        direction: UnitVector3,
        /// Normal of the sketch plane the line lies in; the decoder stores it at
        /// unit length.
        normal: UnitVector3,
    },
    /// A circular arc.
    Arc {
        /// Arc center in sketch space, millimetres.
        center: FinitePoint3,
        /// Normal of the sketch plane the arc lies in; the decoder admits a norm
        /// within `1e-9` of one.
        normal: UnitVector3,
        /// Zero-angle direction for `start_angle`/`end_angle`; the decoder admits a
        /// norm within `1e-9` of one.
        reference_direction: UnitVector3,
        /// Arc radius in millimetres.
        radius: PositiveLength,
        /// Start angle in radians, measured from `reference_direction`.
        start_angle: Angle,
        /// End angle in radians, measured from `reference_direction`.
        end_angle: Angle,
    },
    /// An elliptical arc or a full ellipse. Its point at the parameter `t` is
    /// `center + major_radius cos t major_direction + minor_radius sin t
    /// minor_direction`, from `start_parameter` to `end_parameter`.
    Ellipse {
        /// Ellipse center in sketch space, millimetres.
        center: FinitePoint3,
        /// Major axis direction; the decoder admits a norm within `1e-9` of one.
        major_direction: UnitVector3,
        /// Minor axis direction, perpendicular to `major_direction`.
        minor_direction: UnitVector3,
        /// Major radius in millimetres.
        major_radius: PositiveLength,
        /// Minor radius in millimetres, at most `major_radius`.
        minor_radius: PositiveLength,
        /// Start parameter in radians.
        start_parameter: Angle,
        /// End parameter in radians.
        end_parameter: Angle,
    },
    /// A NURBS (procedural spline) curve.
    Nurbs {
        /// Record index of the underlying carrier geometry, when the NURBS record
        /// references one; `None` when the control data is self-contained.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        carrier_reference: Option<u64>,
        /// Source per-file dynamic three-digit ASCII class tag naming the NURBS subtype.
        subtype_class_tag: DesignClassTag,
        /// Record index of the NURBS subtype record.
        subtype_record_index: u32,
        /// Admitted degree, fit tolerance, knots and poles; source scalar width is eight.
        geometry: SketchNurbsGeometry,
    },
    /// A conic: a rational quadratic arc from its start through the pull of
    /// its apex to its end.
    Conic {
        /// Shape ratio in `(0, 1)`.
        rho: PositiveReal,
        /// Degree-2 rational poles start, apex and end, in millimetres.
        geometry: SketchNurbsGeometry,
    },
}

struct NurbsPoints<'a>(&'a SketchNurbsPoles);

impl Serialize for NurbsPoints<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.points())
    }
}

struct NurbsWeights<'a>(&'a SketchNurbsPoles);

impl Serialize for NurbsWeights<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.weights())
    }
}

impl Serialize for SketchCurveGeometry {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(tag = "kind", rename_all = "snake_case")]
        enum WireRef<'a> {
            Line {
                start: Point3,
                end: Point3,
                direction: Vector3,
                normal: Vector3,
            },
            Arc {
                center: Point3,
                normal: Vector3,
                reference_direction: Vector3,
                radius: f64,
                start_angle: f64,
                end_angle: f64,
            },
            Ellipse {
                center: Point3,
                major_direction: Vector3,
                minor_direction: Vector3,
                major_radius: f64,
                minor_radius: f64,
                start_parameter: f64,
                end_parameter: f64,
            },
            Nurbs {
                #[serde(skip_serializing_if = "Option::is_none")]
                carrier_reference: Option<u64>,
                subtype_class_tag: &'a str,
                subtype_record_index: u32,
                degree: u32,
                fit_tolerance: f64,
                scalar_width: u32,
                knots: &'a [f64],
                weights: NurbsWeights<'a>,
                control_points: NurbsPoints<'a>,
            },
            Conic {
                rho: f64,
                degree: u32,
                knots: &'a [f64],
                weights: NurbsWeights<'a>,
                control_points: NurbsPoints<'a>,
            },
        }
        let view = match self {
            Self::Line {
                start,
                end,
                direction,
                normal,
            } => WireRef::Line {
                start: start.get(),
                end: end.get(),
                direction: *direction.as_raw(),
                normal: *normal.as_raw(),
            },
            Self::Arc {
                center,
                normal,
                reference_direction,
                radius,
                start_angle,
                end_angle,
            } => WireRef::Arc {
                center: center.get(),
                normal: *normal.as_raw(),
                reference_direction: *reference_direction.as_raw(),
                radius: radius.get(),
                start_angle: start_angle.get(),
                end_angle: end_angle.get(),
            },
            Self::Ellipse {
                center,
                major_direction,
                minor_direction,
                major_radius,
                minor_radius,
                start_parameter,
                end_parameter,
            } => WireRef::Ellipse {
                center: center.get(),
                major_direction: *major_direction.as_raw(),
                minor_direction: *minor_direction.as_raw(),
                major_radius: major_radius.get(),
                minor_radius: minor_radius.get(),
                start_parameter: start_parameter.get(),
                end_parameter: end_parameter.get(),
            },
            Self::Nurbs {
                carrier_reference,
                subtype_class_tag,
                subtype_record_index,
                geometry,
            } => WireRef::Nurbs {
                carrier_reference: *carrier_reference,
                subtype_class_tag: subtype_class_tag.as_str(),
                subtype_record_index: *subtype_record_index,
                degree: geometry.degree,
                fit_tolerance: geometry.fit_tolerance.get(),
                scalar_width: 8,
                knots: &geometry.knots,
                weights: NurbsWeights(&geometry.poles),
                control_points: NurbsPoints(&geometry.poles),
            },
            Self::Conic { rho, geometry } => WireRef::Conic {
                rho: rho.get(),
                degree: geometry.degree,
                knots: &geometry.knots,
                weights: NurbsWeights(&geometry.poles),
                control_points: NurbsPoints(&geometry.poles),
            },
        };
        view.serialize(serializer)
    }
}

const EPS_SKETCH_LINE_FRAME: f64 = 1.0e-9;
const EPS_SKETCH_ARC_FRAME: f64 = 1.0e-9;
const EPS_SKETCH_ELLIPSE_AXES: f64 = 1.0e-9;
const EPS_SKETCH_TURN: f64 = 1.0e-9;
const EPS_SKETCH_SWEEP: f64 = 1.0e-12;

/// Whether a circular or elliptic arc sweeps some part of one turn, or all of it.
fn sweeps_one_turn(start: Angle, end: Angle) -> bool {
    (EPS_SKETCH_SWEEP..=std::f64::consts::TAU + EPS_SKETCH_TURN)
        .contains(&(end.get() - start.get()).abs())
}

impl SketchCurveGeometry {
    pub fn line_from_parts(
        start: FinitePoint3,
        end: FinitePoint3,
        direction: UnitVector3,
        normal: UnitVector3,
    ) -> Result<Self, String> {
        let start_raw = start.get();
        let end_raw = end.get();
        let displacement = FiniteVector3::new(Vector3::new(
            end_raw.x - start_raw.x,
            end_raw.y - start_raw.y,
            end_raw.z - start_raw.z,
        ))
        .ok_or("line endpoint displacement overflows")?;
        let displacement_raw = displacement.get();
        let source_displacement = FiniteVector3::new(Vector3::new(
            displacement_raw.x / 10.0,
            displacement_raw.y / 10.0,
            displacement_raw.z / 10.0,
        ))
        .ok_or("line source-unit displacement overflows")?;
        let canonical = UnitVector3::normalized(source_displacement.get())
            .ok_or("line endpoint displacement is zero in source units")?;
        let difference = *direction.as_raw() - *canonical.as_raw();
        if difference.norm() > EPS_SKETCH_LINE_FRAME {
            return Err("line direction disagrees with endpoints".into());
        }
        if canonical.as_raw().dot(*normal.as_raw()).abs() > EPS_SKETCH_LINE_FRAME {
            return Err("line normal is not perpendicular to its direction".into());
        }
        Ok(Self::Line {
            start,
            end,
            direction: canonical,
            normal,
        })
    }

    pub fn line(
        start: Point3,
        end: Point3,
        direction: Vector3,
        normal: Vector3,
    ) -> Result<Self, String> {
        Self::line_from_parts(
            FinitePoint3::new(start).ok_or("line start is not finite")?,
            FinitePoint3::new(end).ok_or("line end is not finite")?,
            UnitVector3::new(direction).ok_or("line direction is not unit")?,
            UnitVector3::new(normal).ok_or("line normal is not unit")?,
        )
    }

    pub fn arc_from_parts(
        center: FinitePoint3,
        normal: UnitVector3,
        reference_direction: UnitVector3,
        radius: PositiveLength,
        start_angle: Angle,
        end_angle: Angle,
    ) -> Result<Self, String> {
        let normal_raw = normal.as_raw();
        let reference_raw = reference_direction.as_raw();
        let dot = normal_raw.x * reference_raw.x
            + normal_raw.y * reference_raw.y
            + normal_raw.z * reference_raw.z;
        if dot.abs() > EPS_SKETCH_ARC_FRAME {
            return Err("arc frame directions are not perpendicular".into());
        }
        if start_angle.get().abs() > std::f64::consts::TAU + EPS_SKETCH_ARC_FRAME
            || end_angle.get().abs() > std::f64::consts::TAU + EPS_SKETCH_ARC_FRAME
            || !sweeps_one_turn(start_angle, end_angle)
        {
            return Err("arc sweep is outside the source domain".into());
        }
        Ok(Self::Arc {
            center,
            normal,
            reference_direction,
            radius,
            start_angle,
            end_angle,
        })
    }

    pub fn arc(
        center: Point3,
        normal: Vector3,
        reference_direction: Vector3,
        radius: f64,
        start_angle: f64,
        end_angle: f64,
    ) -> Result<Self, String> {
        Self::arc_from_parts(
            FinitePoint3::new(center).ok_or("arc center is not finite")?,
            UnitVector3::new(normal).ok_or("arc normal is not unit")?,
            UnitVector3::new(reference_direction).ok_or("arc reference direction is not unit")?,
            PositiveLength::new(radius).ok_or("arc radius must be positive and finite")?,
            Angle::new(start_angle).ok_or("arc start angle is not finite")?,
            Angle::new(end_angle).ok_or("arc end angle is not finite")?,
        )
    }

    pub fn ellipse_from_parts(
        center: FinitePoint3,
        [major_direction, minor_direction]: [UnitVector3; 2],
        [major_radius, minor_radius]: [PositiveLength; 2],
        [start_parameter, end_parameter]: [Angle; 2],
    ) -> Result<Self, String> {
        if major_direction
            .as_raw()
            .dot(*minor_direction.as_raw())
            .abs()
            > EPS_SKETCH_ELLIPSE_AXES
        {
            return Err("ellipse axis directions are not perpendicular".into());
        }
        if minor_radius.get() > major_radius.get() {
            return Err("ellipse minor radius exceeds its major radius".into());
        }
        if start_parameter.get().abs() > 2.0 * std::f64::consts::TAU + EPS_SKETCH_TURN
            || end_parameter.get().abs() > 2.0 * std::f64::consts::TAU + EPS_SKETCH_TURN
            || !sweeps_one_turn(start_parameter, end_parameter)
        {
            return Err("ellipse parameter range is outside the source domain".into());
        }
        Ok(Self::Ellipse {
            center,
            major_direction,
            minor_direction,
            major_radius,
            minor_radius,
            start_parameter,
            end_parameter,
        })
    }

    pub fn ellipse(
        center: Point3,
        [major_direction, minor_direction]: [Vector3; 2],
        [major_radius, minor_radius]: [f64; 2],
        [start_parameter, end_parameter]: [f64; 2],
    ) -> Result<Self, String> {
        Self::ellipse_from_parts(
            FinitePoint3::new(center).ok_or("ellipse center is not finite")?,
            [
                UnitVector3::new(major_direction).ok_or("ellipse major direction is not unit")?,
                UnitVector3::new(minor_direction).ok_or("ellipse minor direction is not unit")?,
            ],
            [
                PositiveLength::new(major_radius)
                    .ok_or("ellipse major radius must be positive and finite")?,
                PositiveLength::new(minor_radius)
                    .ok_or("ellipse minor radius must be positive and finite")?,
            ],
            [
                Angle::new(start_parameter).ok_or("ellipse start parameter is not finite")?,
                Angle::new(end_parameter).ok_or("ellipse end parameter is not finite")?,
            ],
        )
    }

    pub fn nurbs_from_parts(
        carrier_reference: Option<u64>,
        subtype_class_tag: DesignClassTag,
        subtype_record_index: u32,
        geometry: SketchNurbsGeometry,
    ) -> Self {
        Self::Nurbs {
            carrier_reference,
            subtype_class_tag,
            subtype_record_index,
            geometry,
        }
    }

    pub fn conic_from_parts(rho: f64, geometry: SketchNurbsGeometry) -> Result<Self, String> {
        if !(rho > 0.0 && rho < 1.0) {
            return Err("conic rho must lie strictly between 0 and 1".into());
        }
        if geometry.degree != 2
            || geometry.poles.point_count() != 3
            || geometry.poles.weights().len() != 3
        {
            return Err("conic poles must be three weighted degree-2 poles".into());
        }
        Ok(Self::Conic {
            rho: PositiveReal::new(rho).ok_or("conic rho is not finite")?,
            geometry,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SketchNurbsGeometry {
    degree: u32,
    fit_tolerance: NonNegativeLength,
    knots: Vec<f64>,
    poles: SketchNurbsPoles,
}

impl SketchNurbsGeometry {
    pub fn from_parts(
        degree: u32,
        fit_tolerance: f64,
        scalar_width: u32,
        knots: Vec<f64>,
        poles: SketchNurbsPoles,
    ) -> Result<Self, String> {
        if scalar_width != 8 {
            return Err("sketch NURBS scalar_width must be 8".into());
        }
        let fit_tolerance = NonNegativeLength::new(fit_tolerance)
            .ok_or("sketch NURBS fit_tolerance must be finite and nonnegative")?;
        Self::from_checked_parts(degree, fit_tolerance, knots, poles).map_err(ToString::to_string)
    }

    pub fn from_checked_parts(
        degree: u32,
        fit_tolerance: NonNegativeLength,
        knots: Vec<f64>,
        poles: SketchNurbsPoles,
    ) -> Result<Self, &'static str> {
        if knots.len() > 100_000 || poles.point_count() > 100_000 || poles.weights().len() > 100_000
        {
            return Err("sketch NURBS lane count exceeds source limit");
        }
        if degree == 0 {
            return Err("sketch NURBS degree is zero");
        }
        let expected_knots = poles
            .point_count()
            .checked_add(usize::try_from(degree).map_err(|_| "sketch NURBS degree overflows")?)
            .and_then(|count| count.checked_add(1))
            .ok_or("sketch NURBS knot count overflows")?;
        if knots.len() != expected_knots {
            return Err("sketch NURBS knot count must equal control points + degree + 1");
        }
        if !knots_nondecreasing(&knots) {
            return Err("sketch NURBS knots must be nondecreasing");
        }
        for knot in &knots {
            if !knot.is_finite() {
                return Err("sketch NURBS knot is not finite");
            }
        }
        Ok(Self {
            degree,
            fit_tolerance,
            knots,
            poles,
        })
    }

    pub fn degree(&self) -> u32 {
        self.degree
    }

    pub fn fit_tolerance(&self) -> NonNegativeLength {
        self.fit_tolerance
    }

    pub fn knots(&self) -> &[f64] {
        &self.knots
    }

    pub fn knots_copy(&self) -> Vec<f64> {
        self.knots.clone()
    }

    pub fn knot_count(&self) -> usize {
        self.knots.len()
    }

    pub fn poles(&self) -> &SketchNurbsPoles {
        &self.poles
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SketchCurveGeometryWire {
    /// A straight line segment.
    Line {
        /// Start point in sketch space, millimetres.
        start: Point3,
        /// End point in sketch space, millimetres.
        end: Point3,
        /// Direction from `start` to `end`; the decoder stores it at unit length.
        direction: Vector3,
        /// Normal of the sketch plane the line lies in; the decoder stores it at
        /// unit length.
        normal: Vector3,
    },
    /// A circular arc.
    Arc {
        /// Arc center in sketch space, millimetres.
        center: Point3,
        /// Normal of the sketch plane the arc lies in; the decoder admits a norm
        /// within `1e-9` of one.
        normal: Vector3,
        /// Zero-angle direction for `start_angle`/`end_angle`; the decoder admits a
        /// norm within `1e-9` of one.
        reference_direction: Vector3,
        /// Arc radius in millimetres.
        radius: f64,
        /// Start angle in radians, measured from `reference_direction`.
        start_angle: f64,
        /// End angle in radians, measured from `reference_direction`.
        end_angle: f64,
    },
    /// An elliptical arc or a full ellipse.
    Ellipse {
        /// Ellipse center in sketch space, millimetres.
        center: Point3,
        /// Major axis direction; the decoder admits a norm within `1e-9` of one.
        major_direction: Vector3,
        /// Minor axis direction, perpendicular to `major_direction`.
        minor_direction: Vector3,
        /// Major radius in millimetres.
        major_radius: f64,
        /// Minor radius in millimetres, at most `major_radius`.
        minor_radius: f64,
        /// Start parameter in radians.
        start_parameter: f64,
        /// End parameter in radians.
        end_parameter: f64,
    },
    /// A NURBS (procedural spline) curve.
    Nurbs {
        /// Record index of the underlying carrier geometry, when the NURBS record
        /// references one; `None` when the control data is self-contained.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        carrier_reference: Option<u64>,
        /// Source per-file dynamic three-digit ASCII class tag naming the NURBS subtype.
        subtype_class_tag: String,
        /// Record index of the NURBS subtype record.
        subtype_record_index: u32,
        /// Polynomial degree of the curve.
        degree: u32,
        /// Source fit tolerance used when the curve was fitted, in millimetres.
        fit_tolerance: f64,
        /// Width in scalars of each control-point record as stored in the source
        /// (control point components plus weight, before decoding into `control_points`/`weights`).
        scalar_width: u32,
        /// Knot vector, non-decreasing, length `control_points.len() + degree + 1`.
        knots: Vec<f64>,
        /// Per-control-point rational weights, parallel to `control_points`.
        weights: Vec<f64>,
        /// Control points in sketch space, millimetres, parallel to `weights`.
        control_points: Vec<Point3>,
    },
    /// A conic as its rational quadratic poles.
    Conic {
        /// Shape ratio in `(0, 1)`.
        rho: f64,
        /// Polynomial degree, `2`.
        degree: u32,
        /// Knot vector, non-decreasing, length `control_points.len() + degree + 1`.
        knots: Vec<f64>,
        /// Pole weights, parallel to `control_points`.
        weights: Vec<f64>,
        /// Start, apex and end in sketch space, millimetres.
        control_points: Vec<Point3>,
    },
}

impl TryFrom<SketchCurveGeometryWire> for SketchCurveGeometry {
    type Error = String;
    fn try_from(wire: SketchCurveGeometryWire) -> Result<Self, Self::Error> {
        Ok(match wire {
            SketchCurveGeometryWire::Line {
                start,
                end,
                direction,
                normal,
            } => Self::line(start, end, direction, normal)?,
            SketchCurveGeometryWire::Arc {
                center,
                normal,
                reference_direction,
                radius,
                start_angle,
                end_angle,
            } => Self::arc(
                center,
                normal,
                reference_direction,
                radius,
                start_angle,
                end_angle,
            )?,
            SketchCurveGeometryWire::Ellipse {
                center,
                major_direction,
                minor_direction,
                major_radius,
                minor_radius,
                start_parameter,
                end_parameter,
            } => Self::ellipse(
                center,
                [major_direction, minor_direction],
                [major_radius, minor_radius],
                [start_parameter, end_parameter],
            )?,
            SketchCurveGeometryWire::Nurbs {
                carrier_reference,
                subtype_class_tag,
                subtype_record_index,
                degree,
                fit_tolerance,
                scalar_width,
                knots,
                weights,
                control_points,
            } => Self::nurbs_from_parts(
                carrier_reference,
                DesignClassTag::try_from(subtype_class_tag)
                    .map_err(|error| format!("subtype_class_tag: {error}"))?,
                subtype_record_index,
                SketchNurbsGeometry::from_parts(
                    degree,
                    fit_tolerance,
                    scalar_width,
                    knots,
                    SketchNurbsPoles::from_wire(control_points, weights)?,
                )?,
            ),
            SketchCurveGeometryWire::Conic {
                rho,
                degree,
                knots,
                weights,
                control_points,
            } => Self::conic_from_parts(
                rho,
                SketchNurbsGeometry::from_parts(
                    degree,
                    0.0,
                    8,
                    knots,
                    SketchNurbsPoles::from_wire(control_points, weights)?,
                )?,
            )?,
        })
    }
}

#[cfg(test)]
impl From<SketchCurveGeometry> for SketchCurveGeometryWire {
    fn from(geometry: SketchCurveGeometry) -> Self {
        match geometry {
            SketchCurveGeometry::Line {
                start,
                end,
                direction,
                normal,
            } => Self::Line {
                start: start.get(),
                end: end.get(),
                direction: *direction.as_raw(),
                normal: *normal.as_raw(),
            },
            SketchCurveGeometry::Arc {
                center,
                normal,
                reference_direction,
                radius,
                start_angle,
                end_angle,
            } => Self::Arc {
                center: center.get(),
                normal: *normal.as_raw(),
                reference_direction: *reference_direction.as_raw(),
                radius: radius.get(),
                start_angle: start_angle.get(),
                end_angle: end_angle.get(),
            },
            SketchCurveGeometry::Ellipse {
                center,
                major_direction,
                minor_direction,
                major_radius,
                minor_radius,
                start_parameter,
                end_parameter,
            } => Self::Ellipse {
                center: center.get(),
                major_direction: *major_direction.as_raw(),
                minor_direction: *minor_direction.as_raw(),
                major_radius: major_radius.get(),
                minor_radius: minor_radius.get(),
                start_parameter: start_parameter.get(),
                end_parameter: end_parameter.get(),
            },
            SketchCurveGeometry::Nurbs {
                carrier_reference,
                subtype_class_tag,
                subtype_record_index,
                geometry,
            } => {
                let (control_points, weights) = match geometry.poles {
                    SketchNurbsPoles::Polynomial(points) => (
                        points.into_iter().map(FinitePoint3::get).collect(),
                        Vec::new(),
                    ),
                    SketchNurbsPoles::Rational(poles) => poles
                        .into_iter()
                        .map(|pole| (pole.point.get(), pole.weight.get()))
                        .unzip(),
                };
                Self::Nurbs {
                    carrier_reference,
                    subtype_class_tag: subtype_class_tag.into(),
                    subtype_record_index,
                    degree: geometry.degree,
                    fit_tolerance: geometry.fit_tolerance.get(),
                    scalar_width: 8,
                    knots: geometry.knots,
                    weights,
                    control_points,
                }
            }
            SketchCurveGeometry::Conic { rho, geometry } => {
                let control_points = geometry.poles.points().copied().collect();
                let weights = geometry.poles.weights().collect();
                Self::Conic {
                    rho: rho.get(),
                    degree: geometry.degree,
                    knots: geometry.knots,
                    weights,
                    control_points,
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
pub enum SketchNurbsPoles {
    Polynomial(Vec<FinitePoint3>),
    Rational(Vec<SketchNurbsPole>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SketchNurbsPole {
    point: FinitePoint3,
    weight: PositiveReal,
}

impl PartialEq for SketchNurbsPoles {
    fn eq(&self, other: &Self) -> bool {
        self.points().eq(other.points()) && self.weights().eq(other.weights())
    }
}

impl SketchNurbsPoles {
    pub fn from_wire(points: Vec<Point3>, weights: Vec<f64>) -> Result<Self, String> {
        if !weights.is_empty() && points.len() != weights.len() {
            return Err("weights must be absent or match every control_points entry".into());
        }
        let points = points
            .into_iter()
            .map(|point| {
                FinitePoint3::new(point).ok_or("sketch NURBS control point is not finite".into())
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::from_checked_points(points, weights)
    }

    pub fn from_checked_points(
        points: Vec<FinitePoint3>,
        weights: Vec<f64>,
    ) -> Result<Self, String> {
        if weights.is_empty() {
            return Ok(Self::Polynomial(points));
        }
        if points.len() != weights.len() {
            return Err("weights must be absent or match every control_points entry".into());
        }
        Ok(Self::Rational(
            points
                .into_iter()
                .zip(weights)
                .map(|(point, weight)| {
                    Ok(SketchNurbsPole {
                        point,
                        weight: PositiveReal::new(weight)
                            .ok_or("sketch NURBS weight is not positive and finite")?,
                    })
                })
                .collect::<Result<Vec<_>, String>>()?,
        ))
    }

    pub fn point_count(&self) -> usize {
        match self {
            Self::Polynomial(points) => points.len(),
            Self::Rational(poles) => poles.len(),
        }
    }

    pub fn points(&self) -> impl DoubleEndedIterator<Item = &Point3> {
        let (points, poles): (&[FinitePoint3], &[SketchNurbsPole]) = match self {
            Self::Polynomial(points) => (points, &[]),
            Self::Rational(poles) => (&[], poles),
        };
        points
            .iter()
            .map(FinitePoint3::as_raw)
            .chain(poles.iter().map(|pole| pole.point.as_raw()))
    }

    pub fn weights(&self) -> impl ExactSizeIterator<Item = f64> + '_ {
        let poles: &[SketchNurbsPole] = match self {
            Self::Polynomial(_) => &[],
            Self::Rational(poles) => poles,
        };
        poles.iter().map(|pole| pole.weight.get())
    }
}

/// Placement of sketch text about one anchor point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TextPlacement<P> {
    /// Point the text is placed and rotated about, in sketch coordinates.
    pub anchor: P,
    /// Counterclockwise rotation from the sketch u axis.
    pub rotation: cadmpeg_ir::scalar::Angle,
}

#[cfg(test)]
mod tests {
    use super::{SketchCurveGeometry, SketchPoint};
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn a_stored_derivation_keeps_its_sources_and_their_assumptions() {
        let source = |every_name: bool| super::SketchDerivationResolvedSource {
            member_record_index: 40,
            state_id: 3,
            brep_source: Some("body.smbh".into()),
            entity_kind: super::SketchDerivationEntityKind::Face,
            slot: 21,
            history_assumed: false,
            every_name,
        };
        let place = |keys: &[&str]| super::DesignOccurrencePlace {
            keys: keys
                .iter()
                .map(|key| (*key).to_owned().try_into().unwrap())
                .collect(),
            placement: crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
        };
        let derivation = super::SketchDerivation {
            id: "f3d:Design/BulkStream.dat:sketch-derivation#9".into(),
            record_index: 9,
            byte_offset: 100,
            version: 1,
            projected: true,
            kind: 1,
            sketch_reference: 5,
            source_reference: 30,
            results: vec![Some(50), None],
            resolved_source: Some(source(true)),
            resolved_sketch_source: None,
            datum_source: Some(super::SketchDerivationDatumSource {
                member_record_index: 40,
                entity_record_index: 12,
            }),
            sibling_candidates: vec![source(false), source(true)],
            sibling_occurrence_records: Vec::new(),
            assumed_source: Some(super::SketchDerivationAssumedSource {
                source: source(false),
                occurrence_records: vec![60],
                of_first_operand: true,
            }),
            source_places: Some(super::SketchDerivationPlaces {
                own: place(&[]),
                source: place(&["1", "2"]),
                assumed: true,
            }),
        };
        let stored = json::to_value(&derivation).unwrap();
        assert!(stored["sibling_candidates"][0].get("every_name").is_none());
        let restored: super::SketchDerivation = json::from_value(stored).unwrap();
        assert_eq!(restored, derivation);
    }

    fn native_point_wire(form: &serde_json::Value) -> serde_json::Value {
        let mut wire = json!({
            "id": "point", "record_index": 1, "class_tag": "000",
            "byte_offset": 0, "coordinate_offset": 1, "record_form": form,
            "paired_reference": 2, "coordinates": {"u": 2.0, "v": 3.0},
            "depth": 0.0, "companion": {"incident_curves": [7, 2]}
        });
        if wire["record_form"]["kind"] != "version0" {
            wire["persistent_id"] = json!(4);
            wire["closure"] = json!({"selector": 0, "state": 0});
        }
        wire
    }

    #[test]
    fn sketch_point_write_checks_its_own_incident_circular_center() {
        let mut wire =
            native_point_wire(&json!({"kind": "version11", "padded_paired_reference": false}));
        wire["id"] = json!("f3d:stream:sketch-point#1");
        wire["flags"] = json!("0000000000000001");
        wire["closure"] = json!({"selector": 0, "state": 1});
        wire["companion"] = json!({"incident_curves": [7]});
        let point: SketchPoint = json::from_value(wire.clone()).unwrap();
        let curve: super::SketchCurveIdentity = json::from_value(json!({
            "id": "f3d:stream:sketch-curve#7", "record_index": 7,
            "class_tag": "000", "byte_offset": 0, "geometry_offset": 0,
            "owner_reference": 17, "primary_id": 1, "secondary_id": 0,
            "geometry": {"kind": "arc", "center": {"x": 2.0, "y": 3.0, "z": 0.0},
                "normal": {"x": 0.0, "y": 0.0, "z": 1.0},
                "reference_direction": {"x": 1.0, "y": 0.0, "z": 0.0},
                "radius": 1.0, "start_angle": 0.0, "end_angle": 1.0}
        }))
        .unwrap();
        let by_record = super::curves_by_record(std::slice::from_ref(&curve));
        assert!(point.validate_for_write(&by_record).is_ok());
        assert!(point
            .validate_for_write(&super::curves_by_record(&[]))
            .is_err());
        let mut wrong_stream = curve.clone();
        wrong_stream.id = "f3d:other:sketch-curve#7".into();
        assert!(point
            .validate_for_write(&super::curves_by_record(&[wrong_stream]))
            .is_err());
        let mut moved = point.clone();
        moved
            .try_set_coordinates(cadmpeg_ir::math::Point2 { u: 2.5, v: 3.0 })
            .unwrap();
        assert!(moved.validate_for_write(&by_record).is_err());
        wire["closure"] = json!({"selector": 4, "state": 0});
        let wrong_closure: SketchPoint = json::from_value(wire).unwrap();
        assert!(wrong_closure.validate_for_write(&by_record).is_err());
    }

    #[test]
    fn an_arc_sweeps_at_most_one_turn() {
        use cadmpeg_ir::math::{Point3, Vector3};
        use std::f64::consts::TAU;

        let arc = |start, end| {
            SketchCurveGeometry::arc(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
                start,
                end,
            )
        };
        for (start, end) in [(0.0, TAU), (TAU, 0.0), (-1.0, 1.0)] {
            assert!(arc(start, end).is_ok(), "{start} {end}");
        }
        for (start, end) in [(-1.0, TAU), (TAU, -TAU), (1.0, 1.0)] {
            assert!(arc(start, end).is_err(), "{start} {end}");
        }
    }

    #[test]
    fn a_native_nurbs_curve_has_a_degree() {
        for (degree, knots, holds) in [
            (1, vec![0.0, 0.0, 1.0, 1.0], true),
            (0, vec![0.0, 0.5, 1.0], false),
        ] {
            let geometry = json::from_value::<SketchCurveGeometry>(json!({
                "kind": "nurbs", "carrier_reference": 1, "subtype_class_tag": "123",
                "subtype_record_index": 2, "degree": degree, "fit_tolerance": 0.0,
                "scalar_width": 8, "knots": knots, "weights": [],
                "control_points": [
                    {"x": 0.0, "y": 0.0, "z": 0.0},
                    {"x": 1.0, "y": 0.0, "z": 0.0}
                ]
            }));
            assert_eq!(geometry.is_ok(), holds, "{geometry:?}");
        }
    }

    fn native_conic_wire() -> serde_json::Value {
        json!({
            "kind": "conic",
            "rho": 0.6,
            "degree": 2,
            "knots": [0.0, 0.0, 0.0, 4.5, 4.5, 4.5],
            "weights": [1.0, 1.5, 1.0],
            "control_points": [
                {"x": 0.0, "y": 0.0, "z": 0.0},
                {"x": 20.0, "y": 20.0, "z": 0.0},
                {"x": 40.0, "y": 0.0, "z": 0.0}
            ]
        })
    }

    #[test]
    fn native_conic_wire_reads_back_and_matches_the_owned_wire() {
        let geometry: SketchCurveGeometry = json::from_value(native_conic_wire()).unwrap();
        assert_eq!(json::to_value(&geometry).unwrap(), native_conic_wire());
        let owned = super::SketchCurveGeometryWire::from(geometry.clone());
        assert_eq!(
            json::to_vec(&geometry).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}
