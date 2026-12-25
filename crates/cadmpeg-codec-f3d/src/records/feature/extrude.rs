// SPDX-License-Identifier: Apache-2.0
//! Extrude operations, extents, starts and the extrude prologue.

use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

cadmpeg_core::named_optional_field!(
    deserialize_operation_prefix_marker,
    u8,
    "operation_prefix_marker"
);
cadmpeg_core::named_optional_field!(
    deserialize_operation_prefix_marker_offset,
    u64,
    "operation_prefix_marker_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_distance_tail,
    DesignExtrudeDistanceTail,
    "distance_tail"
);
cadmpeg_core::named_optional_field!(
    deserialize_opaque_distance_word,
    DesignExtrudeOpaqueDistanceWord,
    "opaque_distance_word"
);
cadmpeg_core::named_optional_field!(
    deserialize_shape_target,
    DesignExtrudeTargetOrdinal,
    "shape_target"
);
cadmpeg_core::named_optional_field!(deserialize_target_option, NonZeroU32, "target_option");
cadmpeg_core::named_optional_field!(
    deserialize_second_extent_word,
    NonZeroU32,
    "second_extent_word"
);
cadmpeg_core::named_optional_field!(deserialize_first_target_word, u32, "first");
cadmpeg_core::named_optional_field!(deserialize_second_target_word, u32, "second");
/// Boolean result operation stored by an Extrude parameter scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeOperation {
    /// Union the swept volume with the selected bodies.
    Join,
    /// Subtract the swept volume from the selected bodies.
    Cut,
    /// Retain the intersection of the swept volume and selected bodies.
    Intersect,
    /// Create an independent body.
    NewBody,
}

/// Decoded Extrude travel form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeExtent {
    /// Travel a signed fixed distance on the first side of the profile.
    OneSidedDistance,
    /// Travel on the first side until reaching a selected face or shape.
    OneSidedToFace,
    /// Travel on both sides until each side reaches its selected face.
    TwoSidedToFaces,
    /// Travel independent fixed distances on both sides of the profile.
    TwoSidedDistance,
    /// Travel through all material on each side of the profile plane.
    TwoSidedThroughAll,
    /// Travel a fixed distance on the first side and to a selected face on the second side.
    TwoSidedDistanceToFace,
    TwoSidedDistanceToFaceControlOne,
    TwoSidedDistanceThroughAll,
    TwoSidedTargetToDistanceOptionZero,
    TwoSidedToTargetsOptionZero,
    TwoSidedToTargetsOptionTwo,
    TwoSidedThroughAllToFace,
    /// Travel one fixed total distance symmetrically around the profile plane.
    SymmetricDistance,
    /// Travel symmetrically through all material on both sides of the profile plane.
    SymmetricThroughAll,
    /// Travel on the first side until the next material region is exited.
    OneSidedThroughNext,
    /// Travel on the first side through all material.
    OneSidedThroughAll,
}

/// Starting support selected by the fixed Extrude prologue enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeStart {
    /// Start on the selected sketch's plane.
    ProfilePlane,
    /// Start on a parallel offset from the selected sketch's plane.
    OffsetProfilePlane,
    /// Start on a selected face.
    FromFace,
}

/// Indexed-record prefix preceding a reference-aware Extrude prologue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignExtrudePrologueReferenceWire",
    into = "DesignExtrudePrologueReferenceWire"
)]
pub(crate) struct DesignExtrudePrologueReference {
    /// Referenced Design record.
    pub(crate) record_index: u32,
    pub(crate) type_guid: Option<DesignExtrudeReferenceType>,
    /// Byte offset of `record_index`.
    pub(crate) record_index_offset: u64,
    /// Number of zero bytes between `record_index` and the operation or its marker.
    pub(crate) trailing_zero_count: u8,
    /// Byte offset of the optional marker 1 before the operation.
    pub(crate) operation_prefix_marker_offset: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum DesignExtrudeReferenceType {
    #[serde(rename = "2CA5A1CD-C99B-4C9B-91AF-57989148E841")]
    ConstructionGroup,
}

cadmpeg_core::named_optional_field!(
    deserialize_type_guid,
    DesignExtrudeReferenceType,
    "type_guid"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct DesignExtrudePrologueReferenceWire {
    /// Referenced Design record.
    record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_type_guid"
    )]
    type_guid: Option<DesignExtrudeReferenceType>,
    /// Byte offset of `record_index`.
    record_index_offset: u64,
    /// Number of zero bytes between `record_index` and the operation or its marker.
    trailing_zero_count: u8,
    /// Optional marker byte between the zero run and the operation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_prefix_marker"
    )]
    operation_prefix_marker: Option<u8>,
    /// Byte offset of `operation_prefix_marker` when present.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_operation_prefix_marker_offset"
    )]
    operation_prefix_marker_offset: Option<u64>,
}

impl TryFrom<DesignExtrudePrologueReferenceWire> for DesignExtrudePrologueReference {
    type Error = String;
    fn try_from(wire: DesignExtrudePrologueReferenceWire) -> Result<Self, Self::Error> {
        Ok(Self {
            record_index: wire.record_index,
            type_guid: wire.type_guid,
            record_index_offset: wire.record_index_offset,
            trailing_zero_count: wire.trailing_zero_count,
            operation_prefix_marker_offset: match (wire.operation_prefix_marker, wire.operation_prefix_marker_offset) {
                (None, None) => None,
                (Some(1), Some(offset)) => Some(offset),
                _ => return Err("operation_prefix_marker must be 1 and occur with operation_prefix_marker_offset".into()),
            },
        })
    }
}

impl From<DesignExtrudePrologueReference> for DesignExtrudePrologueReferenceWire {
    fn from(record: DesignExtrudePrologueReference) -> Self {
        Self {
            record_index: record.record_index,
            type_guid: record.type_guid,
            record_index_offset: record.record_index_offset,
            trailing_zero_count: record.trailing_zero_count,
            operation_prefix_marker: record.operation_prefix_marker_offset.map(|_| 1),
            operation_prefix_marker_offset: record.operation_prefix_marker_offset,
        }
    }
}

/// Scope-reference ordinal repeated before a whole-body Extrude target extent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeTargetOrdinal {
    /// Zero-based ordinal in the enclosing scope reference table.
    pub(crate) scope_reference_ordinal: u32,
    /// Byte offset of `scope_reference_ordinal`.
    pub(crate) scope_reference_ordinal_offset: u64,
}

/// Control fields beside the side extents of an Extrude, stated where one of
/// them is nonzero.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeSideControls {
    /// Control word five bytes after the first-side extent value.
    pub(crate) first: u32,
    /// Value directly after the second-side extent value.
    pub(crate) second_prefix: u16,
    /// Control word six bytes after the second-side extent value.
    pub(crate) second: u32,
    /// The shape target that the bytes of a through-all first side also spell.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_shape_target"
    )]
    pub(crate) shape_target: Option<DesignExtrudeTargetOrdinal>,
    /// Target option nine bytes after the first-side extent value of a legacy
    /// shifted prologue, when no reading takes its value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_target_option"
    )]
    pub(crate) target_option: Option<NonZeroU32>,
    /// Word thirteen bytes after the first-side extent value of a legacy shifted
    /// prologue whose second-side extent lane is elsewhere, when no reading takes
    /// its value.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_extent_word"
    )]
    pub(crate) second_extent_word: Option<NonZeroU32>,
}

impl DesignExtrudeSideControls {
    /// Whether one of the stored fields is nonzero.
    pub(crate) fn is_stated(self) -> bool {
        self.first != 0
            || self.second_prefix != 0
            || self.second != 0
            || self.target_option.is_some()
            || self.second_extent_word.is_some()
    }
}

/// The word behind the offset reference of each side that ends at a target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeTargetWords {
    /// The word of the first side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_first_target_word"
    )]
    pub(crate) first: Option<u32>,
    /// The word of the second side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_second_target_word"
    )]
    pub(crate) second: Option<u32>,
}

impl DesignExtrudeTargetWords {
    /// Whether a side has a word.
    pub(crate) fn is_stated(self) -> bool {
        self.first.is_some() || self.second.is_some()
    }
}

/// The nonzero target option of a distance first side that is not an opaque
/// word.
const STATED_TARGET_OPTION: u32 = 1;

/// Fields after a distance first side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeDistanceTail {
    /// Target option at first-side offset 9.
    pub(crate) target_option: u32,
    /// Byte offset of `target_option`.
    pub(crate) target_option_offset: u64,
    /// Measurement word after the side-two taper slot.
    pub(crate) measurement: DesignExtrudeMeasurement,
    /// Byte offset of `measurement`.
    pub(crate) measurement_offset: u64,
}

impl DesignExtrudeDistanceTail {
    /// The target option, when it is an opaque word.
    fn opaque_word(self) -> Option<DesignExtrudeOpaqueDistanceWord> {
        let value = NonZeroU32::new(self.target_option)?;
        (value.get() != STATED_TARGET_OPTION).then_some(DesignExtrudeOpaqueDistanceWord {
            value,
            byte_offset: self.target_option_offset,
        })
    }

    /// Whether a legacy shifted prologue with extent `extent` keeps this tail.
    pub(crate) fn states(self, extent: Option<DesignExtrudeExtent>) -> bool {
        let sided = self.measurement == DesignExtrudeMeasurement::Sided;
        match extent {
            Some(DesignExtrudeExtent::SymmetricDistance) => !sided,
            Some(DesignExtrudeExtent::OneSidedDistance) => sided && self.opaque_word().is_some(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeOpaqueDistanceWord {
    pub(crate) value: NonZeroU32,
    pub(crate) byte_offset: u64,
}

/// Travel form stated by the measurement word of a distance Extrude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeMeasurement {
    /// `0`: a one-sided or two-sided direction.
    Sided,
    /// `1`: the stored distance is the whole symmetric travel.
    WholeTravel,
    /// `2`: the stored distance is the travel on each side.
    EachSide,
}

impl DesignExtrudeMeasurement {
    /// The measurement stored as `value`.
    pub(crate) fn from_raw(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Sided),
            1 => Some(Self::WholeTravel),
            2 => Some(Self::EachSide),
            _ => None,
        }
    }
}

/// Where a thin Extrude puts the wall of one side about its profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeWallLocation {
    /// `0`: inside the regions of a closed profile.
    Side1,
    /// `1`: split equally about the profile.
    Center,
    /// `2`: outside the regions of a closed profile.
    Side2,
}

impl DesignExtrudeWallLocation {
    /// The location stored as `value`.
    pub(crate) fn from_raw(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Side1),
            1 => Some(Self::Center),
            2 => Some(Self::Side2),
            _ => None,
        }
    }
}

/// The wall fields of one stored side of an Extrude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeWall {
    /// Where the wall lies.
    pub(crate) location: DesignExtrudeWallLocation,
    /// Byte offset of `location`.
    pub(crate) location_offset: u64,
    /// Record index of the wall-thickness owner that the nullable slot names.
    pub(crate) owner: Option<u32>,
}

/// The thin-wall block after the measurement word of a current
/// reference-aware Extrude.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct DesignExtrudeWalls {
    /// `true` makes the result a thin wall about the profile.
    pub(crate) thin: bool,
    /// Byte offset of `thin`.
    pub(crate) thin_offset: u64,
    /// The walls of the first and the second stored side.
    pub(crate) sides: [DesignExtrudeWall; 2],
}

/// Fixed fields preceding an Extrude parameter scope's reference table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    try_from = "DesignExtrudePrologueWire",
    into = "DesignExtrudePrologueWire"
)]
pub(crate) enum DesignExtrudePrologue {
    /// Early distance-only layout with a nullable prefix field.
    LegacyDistance {
        /// Byte offset of the fixed zero prefix when its marker is present.
        prefix_zero_offset: Option<u64>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Byte offset of the fixed extent-kind value `2`.
        #[serde(alias = "extent_discriminator_offset")]
        extent_kind_offset: u64,
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of the geometry-kind integer.
        solid_operation_offset: u64,
    },
    /// Reference-aware layout with an optional indexed-reference prefix.
    ReferenceAware {
        /// Indexed-record prefix, when present.
        reference: Option<DesignExtrudePrologueReference>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side extent discriminators stored after the profile normal and reference slots.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Repeated target-group ordinal in the whole-body target form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_side_target_ordinal: Option<DesignExtrudeTargetOrdinal>,
        /// Target option and measurement of a distance first side.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_distance_tail"
        )]
        distance_tail: Option<DesignExtrudeDistanceTail>,
        opaque_distance_word: Option<DesignExtrudeOpaqueDistanceWord>,
        /// Decoded extent form.
        extent: DesignExtrudeExtent,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
    /// Shifted reference-aware two-sided face-target layout.
    ShiftedReferenceAware {
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side extent discriminators stored in the fixed legacy tail.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Decoded extent form.
        extent: DesignExtrudeExtent,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
    /// Shifted layout without the reference-aware prefix.
    LegacyShifted {
        /// Byte offset of the optional marker 1 before the operation.
        operation_prefix_marker_offset: Option<u64>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side termination discriminators stored after the profile-normal slots.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Decoded extent form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extent: Option<DesignExtrudeExtent>,
        /// Target option and measurement of a symmetric distance, or of a
        /// one-sided distance with an opaque word in its target option.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_distance_tail"
        )]
        distance_tail: Option<DesignExtrudeDistanceTail>,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(rename_all = "snake_case", tag = "layout")]
enum DesignExtrudePrologueWire {
    /// Early distance-only layout with a nullable prefix field.
    LegacyDistance {
        /// Value of the nullable prefix field when its marker is present.
        prefix_value: Option<u32>,
        /// Byte offset of `prefix_value` when present.
        prefix_value_offset: Option<u64>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw extent-kind value (`2 = one-sided distance`).
        #[serde(alias = "extent_discriminator")]
        extent_kind: u32,
        /// Byte offset of `extent_kind`.
        #[serde(alias = "extent_discriminator_offset")]
        extent_kind_offset: u64,
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Raw geometry-kind discriminator (`0 = sheet`, `1 = solid`).
        geometry_kind: u32,
        /// Byte offset of `geometry_kind`.
        geometry_kind_offset: u64,
    },
    /// Reference-aware layout with an optional indexed-reference prefix.
    ReferenceAware {
        /// Indexed-record prefix, when present.
        reference: Option<DesignExtrudePrologueReference>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side extent discriminators stored after the profile normal and reference slots.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Repeated target-group ordinal in the whole-body target form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        first_side_target_ordinal: Option<DesignExtrudeTargetOrdinal>,
        /// Target option and measurement of a distance first side.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_distance_tail"
        )]
        distance_tail: Option<DesignExtrudeDistanceTail>,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_opaque_distance_word"
        )]
        opaque_distance_word: Option<DesignExtrudeOpaqueDistanceWord>,
        /// Decoded extent form.
        extent: DesignExtrudeExtent,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
    /// Shifted reference-aware two-sided face-target layout.
    ShiftedReferenceAware {
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side extent discriminators stored in the fixed legacy tail.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Decoded extent form.
        extent: DesignExtrudeExtent,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
    /// Shifted layout without the reference-aware prefix.
    LegacyShifted {
        /// Optional marker immediately before the operation fields.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation_prefix_marker: Option<u8>,
        /// Byte offset of `operation_prefix_marker` when present.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        operation_prefix_marker_offset: Option<u64>,
        /// Boolean result operation.
        operation: DesignExtrudeOperation,
        /// Byte offset of `operation`.
        operation_offset: u64,
        /// Raw travel-direction and face-extension values.
        #[serde(alias = "extent_discriminators")]
        direction_face_extend_values: [u32; 2],
        /// Per-side termination discriminators stored after the profile-normal slots.
        #[serde(default)]
        side_extent_discriminators: [u32; 2],
        /// Byte offsets parallel to `side_extent_discriminators`.
        #[serde(default)]
        side_extent_discriminator_offsets: [u64; 2],
        /// Decoded extent form.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        extent: Option<DesignExtrudeExtent>,
        /// Target option and measurement of a symmetric distance, or of a
        /// one-sided distance with an opaque word in its target option.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_distance_tail"
        )]
        distance_tail: Option<DesignExtrudeDistanceTail>,
        /// Byte offsets parallel to `direction_face_extend_values`.
        #[serde(alias = "extent_discriminator_offsets")]
        direction_face_extend_offsets: [u64; 2],
        /// Direction-reversal state.
        direction_reversed: bool,
        /// Byte offset of `direction_reversed`.
        direction_reversed_offset: u64,
        /// Whether the operation creates solid rather than sheet geometry.
        solid_operation: bool,
        /// Byte offset of `solid_operation`.
        solid_operation_offset: u64,
        /// Starting support.
        start: DesignExtrudeStart,
        /// Byte offset of `start`.
        start_offset: u64,
    },
}

/// The distance tail of a legacy shifted prologue with extent `extent`.
fn legacy_tail(
    extent: Option<DesignExtrudeExtent>,
    tail: Option<DesignExtrudeDistanceTail>,
) -> Result<Option<DesignExtrudeDistanceTail>, String> {
    if tail.is_none_or(|tail| tail.states(extent)) {
        Ok(tail)
    } else {
        Err("an Extrude measurement word disagrees with its extent".into())
    }
}

impl TryFrom<DesignExtrudePrologueWire> for DesignExtrudePrologue {
    type Error = String;
    fn try_from(wire: DesignExtrudePrologueWire) -> Result<Self, Self::Error> {
        Ok(match wire {
            DesignExtrudePrologueWire::LegacyDistance { prefix_value, prefix_value_offset, operation, operation_offset, extent_kind, extent_kind_offset, direction_reversed, direction_reversed_offset, geometry_kind, geometry_kind_offset } => {
                let prefix_zero_offset = match (prefix_value, prefix_value_offset) {
                    (None, None) => None,
                    (Some(0), Some(offset)) => Some(offset),
                    _ => return Err("prefix_value must be zero and occur with prefix_value_offset".into()),
                };
                if extent_kind != 2 {
                    return Err("extent_kind must be 2 in a legacy distance prologue".into());
                }
                let solid_operation = match geometry_kind {
                    0 => false,
                    1 => true,
                    _ => return Err("geometry_kind must be 0 or 1".into()),
                };
                Self::LegacyDistance { prefix_zero_offset, operation, operation_offset, extent_kind_offset, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset: geometry_kind_offset }
            },
            DesignExtrudePrologueWire::ReferenceAware { reference, operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, first_side_target_ordinal, distance_tail, opaque_distance_word, extent, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset } => {
                let symmetric = matches!(extent, DesignExtrudeExtent::SymmetricDistance | DesignExtrudeExtent::SymmetricThroughAll);
                if distance_tail.is_some_and(|tail| symmetric == (tail.measurement == DesignExtrudeMeasurement::Sided)) {
                    return Err("an Extrude measurement word disagrees with its extent".into());
                }
                Self::ReferenceAware { reference, operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, first_side_target_ordinal, distance_tail, opaque_distance_word, extent, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset }
            }
            DesignExtrudePrologueWire::ShiftedReferenceAware { operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, extent, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset } => Self::ShiftedReferenceAware { operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, extent, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset },
            DesignExtrudePrologueWire::LegacyShifted { operation_prefix_marker, operation_prefix_marker_offset, operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, extent, distance_tail, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset } => Self::LegacyShifted { operation_prefix_marker_offset: match (operation_prefix_marker, operation_prefix_marker_offset) {
                (None, None) => None,
                (Some(1), Some(offset)) => Some(offset),
                _ => return Err("operation_prefix_marker must be 1 and occur with operation_prefix_marker_offset".into()),
            }, operation, operation_offset, direction_face_extend_values, side_extent_discriminators, side_extent_discriminator_offsets, extent, distance_tail: legacy_tail(extent, distance_tail)?, direction_face_extend_offsets, direction_reversed, direction_reversed_offset, solid_operation, solid_operation_offset, start, start_offset },
        })
    }
}

impl From<DesignExtrudePrologue> for DesignExtrudePrologueWire {
    fn from(record: DesignExtrudePrologue) -> Self {
        match record {
            DesignExtrudePrologue::LegacyDistance {
                prefix_zero_offset,
                operation,
                operation_offset,
                extent_kind_offset,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
            } => Self::LegacyDistance {
                prefix_value: prefix_zero_offset.map(|_| 0),
                prefix_value_offset: prefix_zero_offset,
                operation,
                operation_offset,
                extent_kind: 2,
                extent_kind_offset,
                direction_reversed,
                direction_reversed_offset,
                geometry_kind: u32::from(solid_operation),
                geometry_kind_offset: solid_operation_offset,
            },
            DesignExtrudePrologue::ReferenceAware {
                reference,
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                first_side_target_ordinal,
                distance_tail,
                opaque_distance_word,
                extent,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            } => Self::ReferenceAware {
                reference,
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                first_side_target_ordinal,
                distance_tail,
                opaque_distance_word,
                extent,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            },
            DesignExtrudePrologue::ShiftedReferenceAware {
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                extent,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            } => Self::ShiftedReferenceAware {
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                extent,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            },
            DesignExtrudePrologue::LegacyShifted {
                operation_prefix_marker_offset,
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                extent,
                distance_tail,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            } => Self::LegacyShifted {
                operation_prefix_marker: operation_prefix_marker_offset.map(|_| 1),
                operation_prefix_marker_offset,
                operation,
                operation_offset,
                direction_face_extend_values,
                side_extent_discriminators,
                side_extent_discriminator_offsets,
                extent,
                distance_tail,
                direction_face_extend_offsets,
                direction_reversed,
                direction_reversed_offset,
                solid_operation,
                solid_operation_offset,
                start,
                start_offset,
            },
        }
    }
}

impl DesignExtrudePrologue {
    /// Boolean result operation.
    pub(crate) fn operation(self) -> DesignExtrudeOperation {
        match self {
            Self::LegacyDistance { operation, .. }
            | Self::ReferenceAware { operation, .. }
            | Self::ShiftedReferenceAware { operation, .. }
            | Self::LegacyShifted { operation, .. } => operation,
        }
    }

    /// Byte offset of the Boolean result operation.
    pub(crate) fn operation_offset(self) -> u64 {
        match self {
            Self::LegacyDistance {
                operation_offset, ..
            }
            | Self::ReferenceAware {
                operation_offset, ..
            }
            | Self::ShiftedReferenceAware {
                operation_offset, ..
            }
            | Self::LegacyShifted {
                operation_offset, ..
            } => operation_offset,
        }
    }

    /// Decoded extent form.
    pub(crate) fn extent(self) -> Option<DesignExtrudeExtent> {
        match self {
            Self::LegacyDistance { .. } => Some(DesignExtrudeExtent::OneSidedDistance),
            Self::ReferenceAware { extent, .. } => Some(extent),
            Self::ShiftedReferenceAware { extent, .. } => Some(extent),
            Self::LegacyShifted { extent, .. } => extent,
        }
    }

    pub(crate) fn legacy_class_330_blind_cut(start: u64, direction_reversed: bool) -> Option<Self> {
        use cadmpeg_core::decode::u64_from_index;

        use crate::layout::current_extrude_operation_fields as fields;
        use crate::layout::legacy_class_330_blind_cut_extrude_frame as frame;
        use crate::layout::offset_23_extrude_prologue as prefix;

        let absolute = |offset| start.checked_add(u64_from_index(offset));
        let operation_field = |offset| absolute(prefix::OPERATION + offset);
        Some(Self::ReferenceAware {
            reference: None,
            operation: DesignExtrudeOperation::Cut,
            operation_offset: absolute(prefix::OPERATION)?,
            direction_face_extend_values: [1, 2],
            side_extent_discriminators: [1, 0],
            side_extent_discriminator_offsets: [
                absolute(frame::FIRST_SIDE_EXTENT)?,
                absolute(frame::SECOND_SIDE_EXTENT)?,
            ],
            first_side_target_ordinal: None,
            distance_tail: None,
            opaque_distance_word: None,
            extent: DesignExtrudeExtent::OneSidedDistance,
            direction_face_extend_offsets: [
                operation_field(fields::DIRECTION)?,
                operation_field(fields::FACE_EXTEND)?,
            ],
            direction_reversed,
            direction_reversed_offset: operation_field(fields::DIRECTION_REVERSED)?,
            solid_operation: true,
            solid_operation_offset: operation_field(fields::GEOMETRY_KIND)?,
            start: DesignExtrudeStart::ProfilePlane,
            start_offset: operation_field(fields::START_SUPPORT)?,
        })
    }

    /// Shifted legacy profile-plane form whose first side ends at a face.
    pub(crate) fn is_legacy_shifted_to_face(self) -> bool {
        matches!(
            self,
            Self::LegacyShifted {
                operation_prefix_marker_offset: None,
                direction_face_extend_values: [1, 2],
                extent: Some(DesignExtrudeExtent::OneSidedToFace),
                start: DesignExtrudeStart::ProfilePlane,
                ..
            }
        )
    }

    /// Target option and measurement of a distance first side.
    pub(crate) fn distance_tail(self) -> Option<DesignExtrudeDistanceTail> {
        match self {
            Self::ReferenceAware { distance_tail, .. }
            | Self::LegacyShifted { distance_tail, .. } => distance_tail,
            Self::LegacyDistance { .. } | Self::ShiftedReferenceAware { .. } => None,
        }
    }

    pub(crate) fn opaque_distance_word(self) -> Option<DesignExtrudeOpaqueDistanceWord> {
        match self {
            Self::ReferenceAware {
                opaque_distance_word,
                ..
            } => opaque_distance_word,
            Self::LegacyShifted {
                distance_tail: Some(tail),
                ..
            } => tail.opaque_word(),
            _ => None,
        }
    }

    /// Raw travel-direction and face-extension values.
    pub(crate) fn direction_face_extend_values(self) -> Option<[u32; 2]> {
        match self {
            Self::LegacyDistance { .. } => None,
            Self::ReferenceAware {
                direction_face_extend_values,
                ..
            }
            | Self::ShiftedReferenceAware {
                direction_face_extend_values,
                ..
            }
            | Self::LegacyShifted {
                direction_face_extend_values,
                ..
            } => Some(direction_face_extend_values),
        }
    }

    /// Per-side extent values selected by the prologue.
    pub(crate) fn side_extent_discriminators(self) -> Option<[u32; 2]> {
        match self {
            Self::LegacyDistance { .. } => None,
            Self::ReferenceAware {
                side_extent_discriminators,
                ..
            }
            | Self::ShiftedReferenceAware {
                side_extent_discriminators,
                ..
            }
            | Self::LegacyShifted {
                side_extent_discriminators,
                ..
            } => Some(side_extent_discriminators),
        }
    }

    /// Direction-reversal state.
    pub(crate) fn direction_reversed(self) -> bool {
        match self {
            Self::LegacyDistance {
                direction_reversed, ..
            }
            | Self::ReferenceAware {
                direction_reversed, ..
            }
            | Self::ShiftedReferenceAware {
                direction_reversed, ..
            }
            | Self::LegacyShifted {
                direction_reversed, ..
            } => direction_reversed,
        }
    }

    /// Whether the operation creates solid rather than sheet geometry.
    pub(crate) fn solid_operation(self) -> bool {
        match self {
            Self::LegacyDistance {
                solid_operation, ..
            }
            | Self::ReferenceAware {
                solid_operation, ..
            }
            | Self::ShiftedReferenceAware {
                solid_operation, ..
            }
            | Self::LegacyShifted {
                solid_operation, ..
            } => solid_operation,
        }
    }

    /// Starting support.
    pub(crate) fn start(self) -> DesignExtrudeStart {
        match self {
            Self::LegacyDistance { .. } => DesignExtrudeStart::ProfilePlane,
            Self::ReferenceAware { start, .. }
            | Self::ShiftedReferenceAware { start, .. }
            | Self::LegacyShifted { start, .. } => start,
        }
    }
}

mod identity_rewrite;
pub(crate) mod limit_face;
pub(crate) mod opposed_normal;
pub(crate) mod profile_places;
