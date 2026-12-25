// SPDX-License-Identifier: Apache-2.0
//! Circular and rectangular pattern constructions and their instances.

use crate::records::identity::Located;
use crate::records::mesh::{DesignOccurrenceKey, DesignRelaxedGuidText};
use crate::records::recipes::DesignAxis;
use crate::records::sketch_placement::SketchPlacementMatrix;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

cadmpeg_core::named_optional_field!(
    deserialize_component_occurrences,
    DesignComponentPatternOccurrencesWire,
    "component_occurrences"
);
cadmpeg_core::named_optional_field!(
    deserialize_secondary_direction,
    crate::records::identity::Located<[FiniteReal; 3]>,
    "secondary_direction"
);
cadmpeg_core::named_optional_field!(
    deserialize_distribution,
    DesignRectangularPatternDistribution,
    "distribution"
);
cadmpeg_core::named_optional_field!(
    deserialize_instances,
    DesignRectangularPatternInstances,
    "instances"
);
cadmpeg_core::named_optional_field!(
    deserialize_instance_search_cap,
    RectangularPatternSearchCap,
    "instance_search_cap"
);
/// Exact construction carried by a fixed circular-pattern scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignCircularPatternConstruction {
    /// Positive total instance count, including the seed.
    pub(crate) count: NonZeroU32,
    /// Referenced compact count-parameter owner.
    pub(crate) count_record_index: u32,
    /// Byte offset of the evaluated count scalar.
    pub(crate) count_offset: u64,
    /// Total angle. A negative angle turns against the axis direction.
    pub(crate) angle: cadmpeg_ir::scalar::NonZeroAngle,
    /// Referenced total-angle scalar.
    pub(crate) angle_record_index: u32,
    /// Byte offset of the total-angle scalar.
    pub(crate) angle_offset: u64,
    /// Serialized axis construction and its resolved placement.
    pub(crate) axis: DesignCircularPatternAxis,
    /// Referenced axis record.
    pub(crate) axis_record_index: u32,
    /// Referenced persistent selection operand.
    pub(crate) selection_record_index: u32,
    /// The entity that the selection operand names by its persistent identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_entity"
    )]
    pub(crate) axis_entity: Option<DesignPatternAxisEntity>,
    /// Byte offset of the `u8 1` separator of a 130-byte axis record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_separator_flag_offset"
    )]
    pub(crate) axis_separator_flag_offset: Option<u64>,
    /// Symmetric byte of the pattern payload: the instances lie on both sides of the seed.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_symmetric"
    )]
    pub(crate) symmetric: Option<Located<bool>>,
    /// Keys of the suppressed instances that the pattern payload stores,
    /// with the offset of their count: instance `k` of a one-sided pattern
    /// has key `k + 1`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_circular_suppressed"
    )]
    pub(crate) suppressed: Option<Located<Vec<u32>>>,
    /// Compute option of the pattern payload: `0` Optimized, `1` Identical, `2` Adjust.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_compute_option"
    )]
    pub(crate) compute_option: Option<Located<u32>>,
    /// Seed kind of the pattern payload: `0` face, `1` feature, `2` body.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_seed_kind"
    )]
    pub(crate) seed_kind: Option<Located<u32>>,
}

/// The entity that a selection operand names by its persistent identity: an
/// origin axis, a work axis, or a curve of a sketch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPatternAxisEntity {
    /// Identity of the axis, or of the sketch that owns `curve`.
    pub(crate) identity: Located<u64>,
    /// Primary persistent identity of the sketch curve.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_curve"
    )]
    pub(crate) curve: Option<Located<u64>>,
    /// Secondary persistent identity of the sketch curve, where it is nonzero.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_axis_curve_secondary"
    )]
    pub(crate) curve_secondary: Option<Located<u64>>,
}

cadmpeg_core::named_optional_field!(deserialize_axis_curve, Located<u64>, "curve");
cadmpeg_core::named_optional_field!(
    deserialize_axis_curve_secondary,
    Located<u64>,
    "curve_secondary"
);
cadmpeg_core::named_optional_field!(
    deserialize_axis_entity,
    DesignPatternAxisEntity,
    "axis_entity"
);

impl DesignCircularPatternConstruction {
    /// The selection operand of an axis record that stores the axis line.
    pub(crate) fn axis_selection(&self) -> Option<u32> {
        matches!(self.axis, DesignCircularPatternAxis::Inline { .. })
            .then_some(self.selection_record_index)
    }
}

cadmpeg_core::named_optional_field!(deserialize_symmetric, Located<bool>, "symmetric");
cadmpeg_core::named_optional_field!(
    deserialize_circular_suppressed,
    Located<Vec<u32>>,
    "suppressed"
);

cadmpeg_core::named_optional_field!(deserialize_compute_option, Located<u32>, "compute_option");
cadmpeg_core::named_optional_field!(deserialize_seed_kind, Located<u32>, "seed_kind");

cadmpeg_core::named_optional_field!(
    deserialize_axis_separator_flag_offset,
    u64,
    "axis_separator_flag_offset"
);

/// Proven origin and unit normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DesignPlane {
    origin: FinitePoint3,
    normal: UnitVector3,
}

impl DesignPlane {
    pub(crate) fn from_parts(origin: FinitePoint3, normal: FiniteVector3) -> Option<Self> {
        Some(Self {
            origin,
            normal: UnitVector3::new(normal.get())?,
        })
    }
    pub(crate) fn origin(self) -> FinitePoint3 {
        self.origin
    }
    pub(crate) fn normal(self) -> UnitVector3 {
        self.normal
    }
}

/// Entity kind of a circular-pattern axis that a face of revolution supplies.
pub(crate) const AXIS_OF_FACE: u32 = 6;
/// Entity kind of a circular-pattern axis that an origin axis or a work axis
/// supplies.
pub(crate) const AXIS_ENTITY: u32 = 7;
/// Entity kind of a circular-pattern axis that a linear edge supplies.
pub(crate) const AXIS_ALONG_LINEAR_EDGE: u32 = 8;
/// Entity kind of a circular-pattern axis that a circular edge supplies.
pub(crate) const AXIS_OF_CIRCULAR_EDGE: u32 = 9;
/// Entity kind of a circular-pattern axis that a sketch line supplies.
pub(crate) const AXIS_ALONG_SKETCH_LINE: u32 = 10;
/// Entity kind of a circular-pattern axis that a sketch circle or arc supplies.
pub(crate) const AXIS_OF_CIRCULAR_SKETCH_CURVE: u32 = 11;

/// Axis construction carried by a fixed circular-pattern scope.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "DesignCircularPatternAxisWire")]
pub(crate) enum DesignCircularPatternAxis {
    /// Axis coordinates stored directly in the Design record.
    Inline {
        /// Axis origin in source centimetres.
        origin: [FiniteReal; 3],
        /// Byte offset of the first origin coordinate.
        origin_offset: u64,
        /// Axis direction; the decoder stores the serialized displacement at unit
        /// length.
        direction: UnitVector3,
        /// Byte offset of the first direction coordinate.
        direction_offset: u64,
        /// Kind of the entity that supplies the axis.
        entity_kind: Option<u32>,
        /// Byte length of the axis record.
        record_length: Option<u32>,
    },
    /// Axis selected through wrappers of one persistent historical topology identity.
    HistoricalEdge {
        /// Referenced wrappers and the offsets of their shared identity.
        wrappers: cadmpeg_ir::members::NonEmptyMembers<DesignPatternAxisWrapper>,
        /// Persistent ASM identity shared by the wrappers.
        persistent_identity: u64,
        /// Resolved model-space axis, when exact.
        resolved: Option<DesignAxis>,
    },
}

#[cfg(test)]
thread_local! {
    static CIRCULAR_PATTERN_AXIS_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignCircularPatternAxis {
    fn clone(&self) -> Self {
        #[cfg(test)]
        CIRCULAR_PATTERN_AXIS_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        match self {
            Self::Inline {
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind,
                record_length,
            } => Self::Inline {
                origin: *origin,
                origin_offset: *origin_offset,
                direction: *direction,
                direction_offset: *direction_offset,
                entity_kind: *entity_kind,
                record_length: *record_length,
            },
            Self::HistoricalEdge {
                wrappers,
                persistent_identity,
                resolved,
            } => Self::HistoricalEdge {
                wrappers: wrappers.clone(),
                persistent_identity: *persistent_identity,
                resolved: *resolved,
            },
        }
    }
}

struct PatternAxisWrapperIndices<'a>(&'a [DesignPatternAxisWrapper]);
struct PatternAxisIdentityOffsets<'a>(&'a [DesignPatternAxisWrapper]);

impl Serialize for PatternAxisWrapperIndices<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|wrapper| wrapper.record_index))
    }
}

impl Serialize for PatternAxisIdentityOffsets<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|wrapper| wrapper.identity_offset))
    }
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DesignCircularPatternAxisRef<'a> {
    Inline {
        origin: [FiniteReal; 3],
        origin_offset: u64,
        direction: [f64; 3],
        direction_offset: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        entity_kind: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        record_length: Option<u32>,
    },
    HistoricalEdge {
        wrapper_record_indices: PatternAxisWrapperIndices<'a>,
        persistent_identities: [u64; 1],
        identity_offsets: PatternAxisIdentityOffsets<'a>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resolved_origin: Option<FinitePoint3>,
        #[serde(skip_serializing_if = "Option::is_none")]
        resolved_direction: Option<FiniteVector3>,
    },
}

impl Serialize for DesignCircularPatternAxis {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let borrowed = match self {
            Self::Inline {
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind,
                record_length,
            } => DesignCircularPatternAxisRef::Inline {
                origin: *origin,
                origin_offset: *origin_offset,
                direction: [
                    direction.as_raw().x,
                    direction.as_raw().y,
                    direction.as_raw().z,
                ],
                direction_offset: *direction_offset,
                entity_kind: *entity_kind,
                record_length: *record_length,
            },
            Self::HistoricalEdge {
                wrappers,
                persistent_identity,
                resolved,
            } => DesignCircularPatternAxisRef::HistoricalEdge {
                wrapper_record_indices: PatternAxisWrapperIndices(wrappers),
                persistent_identities: [*persistent_identity],
                identity_offsets: PatternAxisIdentityOffsets(wrappers),
                resolved_origin: resolved.map(|axis| axis.origin),
                resolved_direction: resolved.map(|axis| FiniteVector3::from(axis.direction)),
            },
        };
        borrowed.serialize(serializer)
    }
}

/// One historical axis wrapper and the location of its persistent identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct DesignPatternAxisWrapper {
    pub(crate) record_index: u32,
    pub(crate) identity_offset: u64,
}

/// Axis construction carried by a fixed circular-pattern scope.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum DesignCircularPatternAxisWire {
    /// Axis coordinates stored directly in the Design record.
    Inline {
        /// Axis origin in source centimetres.
        origin: [FiniteReal; 3],
        /// Byte offset of the first origin coordinate.
        origin_offset: u64,
        /// Axis direction; the decoder stores the serialized displacement at unit
        /// length.
        direction: [f64; 3],
        /// Byte offset of the first direction coordinate.
        direction_offset: u64,
        /// Kind of the entity that supplies the axis.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entity_kind: Option<u32>,
        /// Byte length of the axis record.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record_length: Option<u32>,
    },
    /// Axis selected through wrappers of one persistent historical topology identity.
    HistoricalEdge {
        /// Referenced Design wrapper records, in serialized order.
        wrapper_record_indices: Vec<u32>,
        /// Persistent ASM identities carried by the wrappers.
        persistent_identities: Vec<u64>,
        /// Identity byte offsets parallel to `wrapper_record_indices`.
        identity_offsets: Vec<u64>,
        /// Resolved model-space axis, when exact.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_origin: Option<FinitePoint3>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resolved_direction: Option<FiniteVector3>,
    },
}

const EPS_CIRCULAR_PATTERN_AXIS_UNIT: f64 = 1.0e-12;

impl DesignCircularPatternAxis {
    pub(crate) fn inline(
        origin: [FiniteReal; 3],
        origin_offset: u64,
        displacement: [f64; 3],
        direction_offset: u64,
        entity_kind: Option<u32>,
        record_length: Option<u32>,
    ) -> Option<Self> {
        let raw = Vector3::from(displacement);
        let length = raw.x.hypot(raw.y).hypot(raw.z);
        if !length.is_finite() || length <= f64::EPSILON {
            return None;
        }
        let direction = if (length - 1.0).abs() <= EPS_CIRCULAR_PATTERN_AXIS_UNIT {
            UnitVector3::new(raw)?
        } else {
            UnitVector3::normalized(raw)?
        };
        Some(Self::Inline {
            origin,
            origin_offset,
            direction,
            direction_offset,
            entity_kind,
            record_length,
        })
    }
}

impl TryFrom<DesignCircularPatternAxisWire> for DesignCircularPatternAxis {
    type Error = String;

    fn try_from(wire: DesignCircularPatternAxisWire) -> Result<Self, Self::Error> {
        match wire {
            DesignCircularPatternAxisWire::Inline {
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind,
                record_length,
            } => Self::inline(
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind,
                record_length,
            )
            .ok_or_else(|| "inline axis direction must be nonzero and finite".into()),
            DesignCircularPatternAxisWire::HistoricalEdge {
                wrapper_record_indices,
                persistent_identities,
                identity_offsets,
                resolved_origin,
                resolved_direction,
            } => {
                if wrapper_record_indices.len() != identity_offsets.len() {
                    return Err(
                        "wrapper_record_indices and identity_offsets must have equal lengths"
                            .into(),
                    );
                }
                let [persistent_identity] = persistent_identities.as_slice() else {
                    return Err("persistent_identities must contain one shared identity".into());
                };
                let resolved = match (resolved_origin, resolved_direction) {
                    (None, None) => None,
                    (Some(origin), Some(direction)) => Some(
                        DesignAxis::from_parts(origin, direction)
                            .ok_or("resolved axis direction must be nonzero")?,
                    ),
                    _ => {
                        return Err(
                            "resolved_origin and resolved_direction must occur together".into()
                        )
                    }
                };
                Ok(Self::HistoricalEdge {
                    wrappers: wrapper_record_indices
                        .into_iter()
                        .zip(identity_offsets)
                        .map(|(record_index, identity_offset)| DesignPatternAxisWrapper {
                            record_index,
                            identity_offset,
                        })
                        .collect::<Vec<_>>()
                        .try_into()
                        .map_err(|_| "historical axis wrappers must be nonempty")?,
                    persistent_identity: *persistent_identity,
                    resolved,
                })
            }
        }
    }
}

#[cfg(test)]
impl From<DesignCircularPatternAxis> for DesignCircularPatternAxisWire {
    fn from(axis: DesignCircularPatternAxis) -> Self {
        match axis {
            DesignCircularPatternAxis::Inline {
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind,
                record_length,
            } => Self::Inline {
                origin,
                origin_offset,
                direction: [
                    direction.as_raw().x,
                    direction.as_raw().y,
                    direction.as_raw().z,
                ],
                direction_offset,
                entity_kind,
                record_length,
            },
            DesignCircularPatternAxis::HistoricalEdge {
                wrappers,
                persistent_identity,
                resolved,
            } => Self::HistoricalEdge {
                wrapper_record_indices: wrappers
                    .iter()
                    .map(|wrapper| wrapper.record_index)
                    .collect(),
                persistent_identities: vec![persistent_identity],
                identity_offsets: wrappers
                    .iter()
                    .map(|wrapper| wrapper.identity_offset)
                    .collect(),
                resolved_origin: resolved.map(|axis| axis.origin),
                resolved_direction: resolved.map(|axis| FiniteVector3::from(axis.direction)),
            },
        }
    }
}

/// Instances one rectangular-pattern instance search admits.
// resource-cap: MAX_RECTANGULAR_PATTERN_INSTANCES = 4
pub(crate) const MAX_RECTANGULAR_PATTERN_INSTANCES: usize = 4_096;

/// Bytes one instance record may span in a rectangular-pattern instance search.
// resource-cap: MAX_RECTANGULAR_PATTERN_RECORD_BYTES = 4
pub(crate) const MAX_RECTANGULAR_PATTERN_RECORD_BYTES: usize = 1 << 20;

/// Bytes the instance records of one rectangular-pattern instance search may
/// span together.
// resource-cap: MAX_RECTANGULAR_PATTERN_SCANNED_BYTES = 4
pub(crate) const MAX_RECTANGULAR_PATTERN_SCANNED_BYTES: usize = 1 << 24;

/// Transform comparisons one rectangular-pattern instance search may make
/// before it leaves the instances unresolved.
pub(crate) const RECTANGULAR_PATTERN_RUN_WORK: usize = 1 << 20;

/// The local cap that stopped a rectangular-pattern instance search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum RectangularPatternSearchCap {
    /// [`MAX_RECTANGULAR_PATTERN_INSTANCES`].
    Instances,
    /// [`MAX_RECTANGULAR_PATTERN_RECORD_BYTES`].
    RecordBytes,
    /// [`MAX_RECTANGULAR_PATTERN_SCANNED_BYTES`].
    ScannedBytes,
    /// [`RECTANGULAR_PATTERN_RUN_WORK`].
    RunWork,
}

impl RectangularPatternSearchCap {
    pub(crate) const ALL: [Self; 4] = [
        Self::Instances,
        Self::RecordBytes,
        Self::ScannedBytes,
        Self::RunWork,
    ];

    /// The name of the constant that holds the cap.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Instances => "MAX_RECTANGULAR_PATTERN_INSTANCES",
            Self::RecordBytes => "MAX_RECTANGULAR_PATTERN_RECORD_BYTES",
            Self::ScannedBytes => "MAX_RECTANGULAR_PATTERN_SCANNED_BYTES",
            Self::RunWork => "RECTANGULAR_PATTERN_RUN_WORK",
        }
    }

    pub(crate) const fn limit(self) -> usize {
        match self {
            Self::Instances => MAX_RECTANGULAR_PATTERN_INSTANCES,
            Self::RecordBytes => MAX_RECTANGULAR_PATTERN_RECORD_BYTES,
            Self::ScannedBytes => MAX_RECTANGULAR_PATTERN_SCANNED_BYTES,
            Self::RunWork => RECTANGULAR_PATTERN_RUN_WORK,
        }
    }
}

/// Ordered scalar lanes carried by a rectangular-pattern scope.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "DesignRectangularPatternConstructionWire")]
pub(crate) struct DesignRectangularPatternConstruction {
    /// Positive U-direction instance count, including the seed.
    u_count: NonZeroU32,
    /// Positive V-direction instance count, including the seed.
    v_count: NonZeroU32,
    /// Signed U-direction distance in source centimetres.
    u_extent: f64,
    /// Signed V-direction distance in source centimetres.
    v_extent: f64,
    /// Parameter-owner records for U count, V count, U extent, and V extent.
    pub(crate) owner_record_indices: [u32; 4],
    /// Evaluated-value offsets parallel to `owner_record_indices`.
    pub(crate) value_offsets: [u64; 4],
    /// Exact serialized instance sequence when one pattern direction is active.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instances: Option<DesignRectangularPatternInstances>,
    /// The local cap that stopped the instance search, so `instances` is absent.
    instance_search_cap: Option<RectangularPatternSearchCap>,
    /// Direction records in U-then-V order; the payload can supply V.
    directions: Vec<DesignRectangularPatternDirection>,
    secondary_direction: Option<crate::records::identity::Located<[FiniteReal; 3]>>,
    /// Distribution bytes of the pattern payload.
    distribution: Option<DesignRectangularPatternDistribution>,
}

/// Distribution bytes of a rectangular-pattern payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignRectangularPatternDistribution {
    /// Payload record.
    pub(crate) record_index: u32,
    /// Direction one places its instances on both sides of the seed.
    pub(crate) symmetric: Located<bool>,
    /// Direction two places its instances on both sides of the seed.
    pub(crate) symmetric_two: Located<bool>,
    /// Each distance owner stores the seed-to-final-instance extent; adjacent spacing otherwise.
    pub(crate) total_extent: Located<bool>,
    /// Compute option: `0` Optimized, `1` Identical, `2` Adjust.
    pub(crate) compute_option: Located<u32>,
    /// Seed kind: `0` face, `1` feature, `2` body.
    pub(crate) seed_kind: Located<u32>,
    /// Count of the marked body references before the fixed fields.
    pub(crate) body_references: Located<u32>,
    /// Body references whose record the stream does not register as a body
    /// browser node.
    pub(crate) untyped_body_references: u32,
    /// Instance keys of the suppressed instances, at the suffix's count.
    pub(crate) suppressed: Located<Vec<u32>>,
}

/// The zero-based direction-one and direction-two grid position of
/// suppressed-instance key `key`: `(s + 1)(s + 2) / 2 - v` with `s = u + v`.
pub(crate) fn suppressed_instance_position(key: u32) -> Option<[u32; 2]> {
    let key = u64::from(key);
    // The largest diagonal `s` whose first key `s(s + 1) / 2 + 1` is at most `key`.
    let mut diagonal = key.checked_mul(2)?.isqrt().checked_sub(1)?;
    while (diagonal + 1) * (diagonal + 2) / 2 < key {
        diagonal += 1;
    }
    let v = (diagonal + 1) * (diagonal + 2) / 2 - key;
    let u = diagonal.checked_sub(v)?;
    Some([u32::try_from(u).ok()?, u32::try_from(v).ok()?])
}

/// Direction record of one active rectangular-pattern direction.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignRectangularPatternDirection {
    /// Referenced direction record.
    pub(crate) record_index: u32,
    /// Referenced selection operand that follows the direction record.
    pub(crate) selection_record_index: u32,
    /// Selection kind `8` or `16`.
    pub(crate) selection_kind: u32,
    /// Kind of the picked entity: 7 is a construction axis, 8 a model edge, and
    /// 10 a sketch curve.
    pub(crate) entity_kind: u32,
    /// Origin in source centimetres.
    pub(crate) origin: [FiniteReal; 3],
    /// Byte offset of the first origin coordinate.
    pub(crate) origin_offset: u64,
    /// Nonzero displacement in source centimetres.
    pub(crate) displacement: [FiniteReal; 3],
    /// Byte offset of the first displacement coordinate.
    pub(crate) displacement_offset: u64,
    /// The entity identity that the tracked entity identity of the selection
    /// operand stores.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_selection_identity"
    )]
    pub(crate) selection_identity: Option<Located<u64>>,
}

cadmpeg_core::named_optional_field!(
    deserialize_selection_identity,
    Located<u64>,
    "selection_identity"
);

impl DesignRectangularPatternDirection {
    /// The unit direction of the displacement, before the extent sign applies.
    pub(crate) fn direction(&self) -> Option<UnitVector3> {
        if !matches!(self.selection_kind, 8 | 16) || !matches!(self.entity_kind, 7 | 8 | 10) {
            return None;
        }
        let vector = Vector3::from(self.displacement.map(FiniteReal::get));
        if self.selection_kind == 16 {
            UnitVector3::new(vector)
        } else {
            UnitVector3::normalized(vector)
        }
    }
}

#[cfg(test)]
thread_local! {
    static RECTANGULAR_PATTERN_CONSTRUCTION_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignRectangularPatternConstruction {
    fn clone(&self) -> Self {
        #[cfg(test)]
        RECTANGULAR_PATTERN_CONSTRUCTION_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            u_count: self.u_count,
            v_count: self.v_count,
            u_extent: self.u_extent,
            v_extent: self.v_extent,
            owner_record_indices: self.owner_record_indices,
            value_offsets: self.value_offsets,
            instances: self.instances.clone(),
            instance_search_cap: self.instance_search_cap,
            directions: self.directions.clone(),
            secondary_direction: self.secondary_direction,
            distribution: self.distribution.clone(),
        }
    }
}

#[derive(Serialize)]
struct DesignRectangularPatternConstructionRef<'a> {
    u_count: u32,
    v_count: u32,
    u_extent: f64,
    v_extent: f64,
    owner_record_indices: [u32; 4],
    value_offsets: [u64; 4],
    #[serde(skip_serializing_if = "Option::is_none")]
    instances: Option<&'a DesignRectangularPatternInstances>,
    #[serde(skip_serializing_if = "Option::is_none")]
    instance_search_cap: Option<RectangularPatternSearchCap>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    directions: &'a [DesignRectangularPatternDirection],
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_direction: Option<crate::records::identity::Located<[FiniteReal; 3]>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    distribution: Option<DesignRectangularPatternDistribution>,
}

impl Serialize for DesignRectangularPatternConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        DesignRectangularPatternConstructionRef {
            u_count: self.u_count.get(),
            v_count: self.v_count.get(),
            u_extent: self.u_extent,
            v_extent: self.v_extent,
            owner_record_indices: self.owner_record_indices,
            value_offsets: self.value_offsets,
            instances: self.instances.as_ref(),
            instance_search_cap: self.instance_search_cap,
            directions: &self.directions,
            secondary_direction: self.secondary_direction,
            distribution: self.distribution.clone(),
        }
        .serialize(serializer)
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct DesignRectangularPatternConstructionWire {
    /// Positive U-direction instance count, including the seed.
    pub(crate) u_count: u32,
    /// Positive V-direction instance count, including the seed.
    pub(crate) v_count: u32,
    /// Signed U-direction distance in source centimetres.
    pub(crate) u_extent: f64,
    /// Signed V-direction distance in source centimetres.
    pub(crate) v_extent: f64,
    /// Parameter-owner records for U count, V count, U extent, and V extent.
    pub(crate) owner_record_indices: [u32; 4],
    /// Evaluated-value offsets parallel to `owner_record_indices`.
    pub(crate) value_offsets: [u64; 4],
    /// Exact serialized instance sequence when one pattern direction is active.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_instances"
    )]
    pub(crate) instances: Option<DesignRectangularPatternInstances>,
    /// The local cap that stopped the instance search, so `instances` is absent.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_instance_search_cap"
    )]
    pub(crate) instance_search_cap: Option<RectangularPatternSearchCap>,
    /// Direction records in U-then-V order; the payload can supply V.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) directions: Vec<DesignRectangularPatternDirection>,
    /// V direction stored in the pattern payload.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_secondary_direction"
    )]
    pub(crate) secondary_direction: Option<crate::records::identity::Located<[FiniteReal; 3]>>,
    /// Distribution bytes of the pattern payload.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_distribution"
    )]
    pub(crate) distribution: Option<DesignRectangularPatternDistribution>,
}

impl TryFrom<DesignRectangularPatternConstructionWire> for DesignRectangularPatternConstruction {
    type Error = &'static str;
    fn try_from(wire: DesignRectangularPatternConstructionWire) -> Result<Self, Self::Error> {
        let u_count = NonZeroU32::new(wire.u_count).ok_or("u_count must be nonzero")?;
        let v_count = NonZeroU32::new(wire.v_count).ok_or("v_count must be nonzero")?;
        if !wire.u_extent.is_finite() || !wire.v_extent.is_finite() {
            return Err("pattern extents must be finite");
        }
        let mut record = Self {
            u_count,
            v_count,
            u_extent: wire.u_extent,
            v_extent: wire.v_extent,
            owner_record_indices: wire.owner_record_indices,
            value_offsets: wire.value_offsets,
            instances: None,
            instance_search_cap: None,
            directions: Vec::new(),
            secondary_direction: None,
            distribution: wire.distribution,
        };
        if record.active_direction_count() == 0 {
            return Err("one direction must repeat over a nonzero distance");
        }
        record.try_set_instances(wire.instances)?;
        if let Some(cap) = wire.instance_search_cap {
            record.mark_instance_search_capped(cap)?;
        }
        record.try_set_secondary_direction(wire.secondary_direction)?;
        record.try_set_directions(wire.directions)?;
        Ok(record)
    }
}

#[cfg(test)]
impl From<DesignRectangularPatternConstruction> for DesignRectangularPatternConstructionWire {
    fn from(value: DesignRectangularPatternConstruction) -> Self {
        Self {
            u_count: value.u_count.get(),
            v_count: value.v_count.get(),
            u_extent: value.u_extent,
            v_extent: value.v_extent,
            owner_record_indices: value.owner_record_indices,
            value_offsets: value.value_offsets,
            instances: value.instances,
            instance_search_cap: value.instance_search_cap,
            directions: value.directions,
            secondary_direction: value.secondary_direction,
            distribution: value.distribution,
        }
    }
}

impl DesignRectangularPatternConstruction {
    pub(crate) fn instances(&self) -> Option<&DesignRectangularPatternInstances> {
        self.instances.as_ref()
    }

    /// The local cap that stopped the instance search, if one did.
    pub(crate) fn instance_search_cap(&self) -> Option<RectangularPatternSearchCap> {
        self.instance_search_cap
    }

    /// Record that the instance search stopped at `cap`.
    pub(crate) fn mark_instance_search_capped(
        &mut self,
        cap: RectangularPatternSearchCap,
    ) -> Result<(), &'static str> {
        if self.instances.is_some() {
            return Err("a capped instance search leaves no instances");
        }
        self.instance_search_cap = Some(cap);
        Ok(())
    }

    pub(crate) fn try_set_instances(
        &mut self,
        instances: Option<DesignRectangularPatternInstances>,
    ) -> Result<(), &'static str> {
        if let Some(run) = &instances {
            let (total, _) = self
                .single_run()
                .ok_or("instances require exactly one active axis")?;
            if u32::try_from(run.instance_count()) != Ok(total) {
                return Err("instances must match the positive total scalar count");
            }
        }
        self.instances = instances;
        Ok(())
    }

    /// The directions that repeat the seed over a nonzero distance.
    pub(crate) fn active_directions(&self) -> [bool; 2] {
        [(self.u_count, self.u_extent), (self.v_count, self.v_extent)]
            .map(|(count, extent)| count.get() > 1 && extent != 0.0)
    }

    pub(crate) fn active_direction_count(&self) -> usize {
        self.active_directions()
            .into_iter()
            .filter(|active| *active)
            .count()
    }

    /// The count and the extent of the one direction with a count above one.
    /// Only such a pattern stores its instances as one run. The other direction
    /// counts even at zero distance, because its coincident instances are stored.
    pub(crate) fn single_run(&self) -> Option<(u32, f64)> {
        match (self.u_count.get(), self.v_count.get()) {
            (count @ 2.., 1) => Some((count, self.u_extent)),
            (1, count @ 2..) => Some((count, self.v_extent)),
            _ => None,
        }
    }

    /// The number of direction records the scope binds: the one U-direction
    /// record beside a payload V direction, or one record per active direction.
    pub(crate) fn bound_direction_record_count(&self) -> usize {
        if self.secondary_direction.is_some() {
            1
        } else {
            self.active_direction_count()
        }
    }

    pub(crate) fn distribution(&self) -> Option<&DesignRectangularPatternDistribution> {
        self.distribution.as_ref()
    }

    pub(crate) fn set_distribution(
        &mut self,
        distribution: Option<DesignRectangularPatternDistribution>,
    ) {
        self.distribution = distribution;
    }

    /// Direction records in U-then-V order; empty when direction binding fails.
    pub(crate) fn directions(&self) -> &[DesignRectangularPatternDirection] {
        &self.directions
    }

    pub(crate) fn try_set_directions(
        &mut self,
        directions: Vec<DesignRectangularPatternDirection>,
    ) -> Result<(), &'static str> {
        if self.secondary_direction.is_some() && directions.len() != 1 {
            return Err("payload V direction requires one U direction record");
        }
        if !directions.is_empty() {
            if directions.len() != self.bound_direction_record_count() {
                return Err("directions must hold one record per active direction");
            }
            if directions.iter().any(|record| record.direction().is_none()) {
                return Err("direction displacements must be nonzero");
            }
        }
        self.directions = directions;
        Ok(())
    }

    pub(crate) fn secondary_direction(
        &self,
    ) -> Option<&crate::records::identity::Located<[FiniteReal; 3]>> {
        self.secondary_direction.as_ref()
    }

    pub(crate) fn try_set_secondary_direction(
        &mut self,
        direction: Option<crate::records::identity::Located<[FiniteReal; 3]>>,
    ) -> Result<(), &'static str> {
        if let Some(direction) = &direction {
            if !self.active_directions()[1]
                || UnitVector3::normalized(Vector3::from(direction.value.map(FiniteReal::get)))
                    .is_none()
            {
                return Err(
                    "secondary direction requires an active direction two and a nonzero vector",
                );
            }
        }
        self.secondary_direction = direction;
        Ok(())
    }

    pub(crate) fn u_count(&self) -> u32 {
        self.u_count.get()
    }
    pub(crate) fn v_count(&self) -> u32 {
        self.v_count.get()
    }
    pub(crate) fn u_extent(&self) -> f64 {
        self.u_extent
    }
    pub(crate) fn v_extent(&self) -> f64 {
        self.v_extent
    }
}

/// Instance key of the seed position of a pattern.
pub(crate) const COMPONENT_PATTERN_SEED_KEY: u32 = 1;

/// The occurrences that the prologue of a component pattern lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignComponentPatternRun {
    pub(crate) seeds: Vec<DesignOccurrenceKey>,
    /// The positions that hold copies, in stored order.
    pub(crate) instances: Vec<DesignComponentPatternInstance>,
    /// Occurrence steps of the scope that place no listed occurrence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) unlisted_steps: Vec<u32>,
}

/// The copies of the seeds at one position of a component pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignComponentPatternInstance {
    /// Instance key, as in the suppressed-instance list of the payload.
    pub(crate) key: u32,
    /// One copy for each seed, in seed order.
    pub(crate) copies: Vec<DesignComponentPatternCopy>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignComponentPatternCopy {
    pub(crate) step_record_index: u32,
    pub(crate) occurrence_guid: DesignOccurrenceKey,
}

impl DesignComponentPatternRun {
    /// Whether each instance holds one copy for each seed at a distinct key.
    pub(crate) fn is_consistent(&self) -> bool {
        let mut keys = std::collections::HashSet::from([COMPONENT_PATTERN_SEED_KEY]);
        !self.seeds.is_empty()
            && self.instances.iter().all(|instance| {
                instance.key != 0
                    && keys.insert(instance.key)
                    && instance.copies.len() == self.seeds.len()
            })
    }

    /// The key of the instance at the one-based `position` of the run.
    pub(crate) fn key(&self, position: u32) -> Option<u32> {
        let position = usize::try_from(position).ok()?.checked_sub(1)?;
        self.instances.get(position).map(|instance| instance.key)
    }
}

/// Serialized placements of one linearized rectangular-pattern instance run.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(try_from = "DesignRectangularPatternInstancesWire")]
pub(crate) enum DesignRectangularPatternInstances {
    Bodies(Vec<DesignPatternInstance>),
    Components {
        component_guid: DesignRelaxedGuidText,
        seed: DesignPatternComponentInstance,
        generated: Vec<DesignPatternComponentInstance>,
    },
}

#[cfg(test)]
thread_local! {
    static RECTANGULAR_PATTERN_INSTANCES_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Clone for DesignRectangularPatternInstances {
    fn clone(&self) -> Self {
        #[cfg(test)]
        RECTANGULAR_PATTERN_INSTANCES_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        match self {
            Self::Bodies(instances) => Self::Bodies(instances.clone()),
            Self::Components {
                component_guid,
                seed,
                generated,
            } => Self::Components {
                component_guid: component_guid.clone(),
                seed: seed.clone(),
                generated: generated.clone(),
            },
        }
    }
}

struct PatternRecordIndices<'a>(&'a DesignRectangularPatternInstances);
struct PatternTransforms<'a>(&'a DesignRectangularPatternInstances);
struct PatternTransformOffsets<'a>(&'a DesignRectangularPatternInstances);
struct PatternGeneratedGuids<'a>(&'a [DesignPatternComponentInstance]);

impl Serialize for PatternRecordIndices<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.frames().map(|frame| frame.record_index))
    }
}

impl Serialize for PatternTransforms<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.frames().map(|frame| &frame.transform.value))
    }
}

impl Serialize for PatternTransformOffsets<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.frames().map(|frame| frame.transform.offset))
    }
}

impl Serialize for PatternGeneratedGuids<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|instance| &instance.occurrence_guid))
    }
}

#[derive(Serialize)]
struct DesignComponentPatternOccurrencesRef<'a> {
    component_guid: &'a DesignRelaxedGuidText,
    seed_occurrence_guid: &'a DesignOccurrenceKey,
    generated_occurrence_guids: PatternGeneratedGuids<'a>,
}

#[derive(Serialize)]
struct DesignRectangularPatternInstancesRef<'a> {
    record_indices: PatternRecordIndices<'a>,
    transforms: PatternTransforms<'a>,
    transform_offsets: PatternTransformOffsets<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    component_occurrences: Option<DesignComponentPatternOccurrencesRef<'a>>,
}

impl Serialize for DesignRectangularPatternInstances {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let component_occurrences = match self {
            Self::Bodies(_) => None,
            Self::Components {
                component_guid,
                seed,
                generated,
            } => Some(DesignComponentPatternOccurrencesRef {
                component_guid,
                seed_occurrence_guid: &seed.occurrence_guid,
                generated_occurrence_guids: PatternGeneratedGuids(generated),
            }),
        };
        DesignRectangularPatternInstancesRef {
            record_indices: PatternRecordIndices(self),
            transforms: PatternTransforms(self),
            transform_offsets: PatternTransformOffsets(self),
            component_occurrences,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct DesignPatternInstance {
    pub(crate) record_index: u32,
    pub(crate) transform: Located<SketchPlacementMatrix>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DesignPatternComponentInstance {
    pub(crate) instance: DesignPatternInstance,
    pub(crate) occurrence_guid: DesignOccurrenceKey,
}

impl DesignRectangularPatternInstances {
    pub(crate) fn instance_count(&self) -> usize {
        match self {
            Self::Bodies(instances) => instances.len(),
            Self::Components { generated, .. } => generated.len() + 1,
        }
    }

    pub(crate) fn frames(&self) -> impl DoubleEndedIterator<Item = &DesignPatternInstance> {
        let (bodies, seed, generated): (
            &[DesignPatternInstance],
            Option<&DesignPatternInstance>,
            &[DesignPatternComponentInstance],
        ) = match self {
            Self::Bodies(instances) => (instances, None, &[]),
            Self::Components {
                seed, generated, ..
            } => (&[], Some(&seed.instance), generated),
        };
        bodies
            .iter()
            .chain(seed)
            .chain(generated.iter().map(|row| &row.instance))
    }
}

/// Serialized placements of one linearized rectangular-pattern instance run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct DesignRectangularPatternInstancesWire {
    /// Seed record followed by the generated-instance records in pattern order.
    record_indices: Vec<u32>,
    /// Row-major local-to-model placements parallel to `record_indices`.
    transforms: Vec<SketchPlacementMatrix>,
    /// Byte offsets of the first transform scalar parallel to `record_indices`.
    transform_offsets: Vec<u64>,
    /// Component occurrences carried by this run when the pattern repeats a component.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_component_occurrences"
    )]
    component_occurrences: Option<DesignComponentPatternOccurrencesWire>,
}

/// Component seed and generated occurrences carried by a rectangular pattern.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignComponentPatternOccurrencesWire {
    /// Reusable local component definition shared by every occurrence.
    component_guid: DesignRelaxedGuidText,
    /// Existing seed occurrence.
    seed_occurrence_guid: DesignOccurrenceKey,
    /// Newly generated occurrences in pattern order after the seed.
    generated_occurrence_guids: Vec<DesignOccurrenceKey>,
}

impl TryFrom<DesignRectangularPatternInstancesWire> for DesignRectangularPatternInstances {
    type Error = String;
    fn try_from(wire: DesignRectangularPatternInstancesWire) -> Result<Self, Self::Error> {
        if wire.record_indices.len() != wire.transforms.len()
            || wire.record_indices.len() != wire.transform_offsets.len()
        {
            return Err(
                "record_indices, transforms, and transform_offsets must have equal lengths".into(),
            );
        }
        let frames = wire
            .record_indices
            .into_iter()
            .zip(wire.transforms)
            .zip(wire.transform_offsets)
            .map(|((record_index, value), offset)| DesignPatternInstance {
                record_index,
                transform: Located { value, offset },
            });
        let Some(component) = wire.component_occurrences else {
            return Ok(Self::Bodies(frames.collect()));
        };
        let mut frames = frames;
        let seed = frames
            .next()
            .ok_or("component_occurrences requires a seed frame")?;
        if frames.len() != component.generated_occurrence_guids.len() {
            return Err(
                "generated_occurrence_guids must match the generated instance frames".into(),
            );
        }
        Ok(Self::Components {
            component_guid: component.component_guid,
            seed: DesignPatternComponentInstance {
                instance: seed,
                occurrence_guid: component.seed_occurrence_guid,
            },
            generated: frames
                .zip(component.generated_occurrence_guids)
                .map(
                    |(instance, occurrence_guid)| DesignPatternComponentInstance {
                        instance,
                        occurrence_guid,
                    },
                )
                .collect(),
        })
    }
}

#[cfg(test)]
impl From<DesignRectangularPatternInstances> for DesignRectangularPatternInstancesWire {
    fn from(instances: DesignRectangularPatternInstances) -> Self {
        let record_indices = instances.frames().map(|row| row.record_index).collect();
        let transforms = instances.frames().map(|row| row.transform.value).collect();
        let transform_offsets = instances.frames().map(|row| row.transform.offset).collect();
        let component_occurrences = match instances {
            DesignRectangularPatternInstances::Bodies(_) => None,
            DesignRectangularPatternInstances::Components {
                component_guid,
                seed,
                generated,
            } => Some(DesignComponentPatternOccurrencesWire {
                component_guid,
                seed_occurrence_guid: seed.occurrence_guid,
                generated_occurrence_guids: generated
                    .into_iter()
                    .map(|row| row.occurrence_guid)
                    .collect(),
            }),
        };
        Self {
            record_indices,
            transforms,
            transform_offsets,
            component_occurrences,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        DesignCircularPatternAxis, DesignCircularPatternAxisWire, DesignPatternAxisWrapper,
        DesignPatternComponentInstance, DesignPatternInstance,
        DesignRectangularPatternConstruction, DesignRectangularPatternConstructionWire,
        DesignRectangularPatternDistribution, DesignRectangularPatternInstances,
        DesignRectangularPatternInstancesWire, RectangularPatternSearchCap,
        CIRCULAR_PATTERN_AXIS_CLONE_COUNT, RECTANGULAR_PATTERN_CONSTRUCTION_CLONE_COUNT,
        RECTANGULAR_PATTERN_INSTANCES_CLONE_COUNT,
    };
    use crate::records::identity::Located;
    use crate::records::recipes::DesignAxis;
    use crate::records::sketch_placement::SketchPlacementMatrix;
    use cadmpeg_core::serde_erase::json;

    #[test]
    fn suppressed_instance_keys_name_their_grid_positions() {
        for (key, position) in [(1, [0, 0]), (2, [0, 1]), (3, [1, 0]), (5, [1, 1])] {
            assert_eq!(super::suppressed_instance_position(key), Some(position));
        }
        for (key, position) in [(6, [2, 0]), (10, [3, 0]), (13, [2, 2]), (15, [4, 0])] {
            assert_eq!(super::suppressed_instance_position(key), Some(position));
        }
        // Every position of a grid has one key, and the key names it back.
        let mut keys = std::collections::BTreeSet::new();
        for u in 0..40u32 {
            for v in 0..40u32 {
                let s = u + v;
                let key = (s + 1) * (s + 2) / 2 - v;
                assert!(keys.insert(key));
                assert_eq!(super::suppressed_instance_position(key), Some([u, v]));
            }
        }
        assert_eq!(super::suppressed_instance_position(0), None);
        assert!(super::suppressed_instance_position(u32::MAX).is_some());
    }

    use std::num::NonZeroU32;

    fn frame(index: u32) -> DesignPatternInstance {
        DesignPatternInstance {
            record_index: index,
            transform: Located {
                value: SketchPlacementMatrix::IDENTITY,
                offset: u64::from(index) * 10,
            },
        }
    }

    fn components() -> DesignRectangularPatternInstances {
        DesignRectangularPatternInstances::Components {
            component_guid: "11111111-1111-4111-8111-111111111111"
                .to_owned()
                .try_into()
                .unwrap(),
            seed: DesignPatternComponentInstance {
                instance: frame(1),
                occurrence_guid: "22222222-2222-4222-8222-222222222222"
                    .to_owned()
                    .try_into()
                    .unwrap(),
            },
            generated: vec![DesignPatternComponentInstance {
                instance: frame(2),
                occurrence_guid: "33333333-3333-4333-8333-333333333333"
                    .to_owned()
                    .try_into()
                    .unwrap(),
            }],
        }
    }

    fn construction(
        instances: Option<DesignRectangularPatternInstances>,
    ) -> DesignRectangularPatternConstruction {
        DesignRectangularPatternConstruction {
            u_count: NonZeroU32::new(2).unwrap(),
            v_count: NonZeroU32::new(1).unwrap(),
            u_extent: 10.0,
            v_extent: 0.0,
            owner_record_indices: [1, 2, 3, 4],
            value_offsets: [10, 20, 30, 40],
            instances,
            instance_search_cap: None,
            directions: Vec::new(),
            secondary_direction: None,
            distribution: None,
        }
    }

    fn circular_axis(resolved: bool) -> DesignCircularPatternAxis {
        DesignCircularPatternAxis::HistoricalEdge {
            wrappers: vec![
                DesignPatternAxisWrapper {
                    record_index: 1,
                    identity_offset: 20,
                },
                DesignPatternAxisWrapper {
                    record_index: 2,
                    identity_offset: 30,
                },
            ]
            .try_into()
            .unwrap(),
            persistent_identity: 7,
            resolved: resolved.then(|| DesignAxis {
                origin: cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                    0.0, 0.0, 0.0,
                ))
                .unwrap(),
                direction: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                    0.0, 0.0, 1.0,
                ))
                .unwrap(),
            }),
        }
    }

    #[test]
    fn circular_pattern_axis_borrowed_wire_matches_owned_wire_bytes() {
        let zero = cadmpeg_ir::scalar::FiniteReal::new(0.0).unwrap();
        let inline = DesignCircularPatternAxis::Inline {
            origin: [zero; 3],
            origin_offset: 10,
            direction: cadmpeg_ir::units::UnitVector3::new(cadmpeg_ir::math::Vector3::new(
                1.0, 0.0, 0.0,
            ))
            .unwrap(),
            direction_offset: 20,
            entity_kind: Some(9),
            record_length: Some(221),
        };
        for axis in [inline, circular_axis(false), circular_axis(true)] {
            let owned = DesignCircularPatternAxisWire::from(axis.clone());
            assert_eq!(json::to_vec(&axis).unwrap(), json::to_vec(&owned).unwrap());
        }
    }

    #[test]
    fn circular_pattern_axis_native_retained_limit_refuses_before_clone() {
        let axis = circular_axis(true);
        crate::test_support::native_fixture::assert_nested_native_retained_limit(
            "f3d:native:circular-pattern-axis#0",
            &axis,
            "design_parameter_scopes",
            &CIRCULAR_PATTERN_AXIS_CLONE_COUNT,
        );
    }

    #[test]
    fn rectangular_pattern_instances_borrowed_wire_matches_owned_wire_bytes() {
        for instances in [
            DesignRectangularPatternInstances::Bodies(vec![frame(1), frame(2)]),
            components(),
        ] {
            let owned = DesignRectangularPatternInstancesWire::from(instances.clone());
            assert_eq!(
                json::to_vec(&instances).unwrap(),
                json::to_vec(&owned).unwrap()
            );
        }
    }

    #[test]
    fn rectangular_pattern_instances_native_retained_limit_refuses_before_clone() {
        let instances = components();
        crate::test_support::native_fixture::assert_nested_native_retained_limit(
            "f3d:native:pattern-instances#0",
            &instances,
            "design_parameter_scopes",
            &RECTANGULAR_PATTERN_INSTANCES_CLONE_COUNT,
        );
    }

    #[test]
    fn rectangular_pattern_construction_borrowed_wire_matches_owned_wire_bytes() {
        for record in [construction(None), construction(Some(components()))] {
            let owned = DesignRectangularPatternConstructionWire::from(record.clone());
            assert_eq!(
                json::to_vec(&record).unwrap(),
                json::to_vec(&owned).unwrap()
            );
        }
    }

    #[test]
    fn rectangular_pattern_construction_native_retained_limit_refuses_before_clone() {
        let construction = construction(Some(components()));
        crate::test_support::native_fixture::assert_nested_native_retained_limit(
            "f3d:native:pattern-construction#0",
            &construction,
            "design_parameter_scopes",
            &RECTANGULAR_PATTERN_CONSTRUCTION_CLONE_COUNT,
        );
    }

    #[test]
    fn historical_pattern_axis_refuses_empty_wrapper_arrays() {
        let mut wire = json::to_value(circular_axis(false)).unwrap();
        wire["wrapper_record_indices"] = cadmpeg_core::json!([]);
        wire["identity_offsets"] = cadmpeg_core::json!([]);
        let error = json::from_value::<DesignCircularPatternAxis>(wire).unwrap_err();
        assert!(error.to_string().contains("wrappers must be nonempty"));
    }

    #[test]
    fn rectangular_pattern_instances_validate_scalar_count_and_active_axis() {
        for count in [0, 1, 3] {
            let mut record = construction(Some(components()));
            let previous = json::to_vec(&record).unwrap();
            let frames = (0..count).map(frame).collect();
            assert!(record
                .try_set_instances(Some(DesignRectangularPatternInstances::Bodies(frames)))
                .is_err());
            assert_eq!(json::to_vec(&record).unwrap(), previous);
            let mut wire = json::to_value(&record).unwrap();
            wire["instances"] = json::to_value(DesignRectangularPatternInstances::Bodies(
                (0..count).map(frame).collect(),
            ))
            .unwrap();
            assert!(json::from_value::<DesignRectangularPatternConstruction>(wire).is_err());
        }
        let mut wire = DesignRectangularPatternConstructionWire::from(construction(None));
        wire.v_count = 2;
        wire.v_extent = 1.0;
        wire.instances = Some(DesignRectangularPatternInstances::Bodies(vec![
            frame(1),
            frame(2),
            frame(3),
            frame(4),
        ]));
        assert!(DesignRectangularPatternConstruction::try_from(wire).is_err());
    }

    #[test]
    fn rectangular_pattern_admits_a_coincident_direction() {
        let wire = |u_count, v_count, u_extent, v_extent| {
            let mut wire = DesignRectangularPatternConstructionWire::from(construction(None));
            wire.u_count = u_count;
            wire.v_count = v_count;
            wire.u_extent = u_extent;
            wire.v_extent = v_extent;
            DesignRectangularPatternConstruction::try_from(wire)
        };
        let coincident = wire(3, 3, 2.0, 0.0).expect("coincident second direction");
        assert_eq!(coincident.active_direction_count(), 1);
        assert_eq!(wire(3, 2, 2.0, -1.0).unwrap().active_direction_count(), 2);
        assert!(wire(3, 3, 0.0, 0.0).is_err());
        assert!(wire(1, 1, 0.0, 0.0).is_err());
        // A count-one direction can keep a distance; it places only the seed.
        assert_eq!(wire(3, 1, 2.0, 1.0).unwrap().active_direction_count(), 1);
        assert!(wire(1, 1, 2.0, 1.0).is_err());
        assert!(wire(1, 3, 2.0, 0.0).is_err());
        assert!(wire(3, 1, f64::INFINITY, 0.0).is_err());

        let mut wire = DesignRectangularPatternConstructionWire::from(coincident);
        wire.distribution = Some(DesignRectangularPatternDistribution {
            record_index: 9,
            symmetric: Located {
                value: true,
                offset: 109,
            },
            symmetric_two: Located {
                value: false,
                offset: 110,
            },
            total_extent: Located {
                value: false,
                offset: 158,
            },
            compute_option: Located {
                value: 2,
                offset: 146,
            },
            seed_kind: Located {
                value: 1,
                offset: 150,
            },
            body_references: Located {
                value: 1,
                offset: 134,
            },
            untyped_body_references: 0,
            suppressed: Located {
                value: Vec::new(),
                offset: 158,
            },
        });
        let record = DesignRectangularPatternConstruction::try_from(wire.clone()).unwrap();
        assert_eq!(record.distribution(), wire.distribution.as_ref());
        let json = json::to_value(&record).unwrap();
        assert_eq!(
            json::from_value::<DesignRectangularPatternConstruction>(json).unwrap(),
            record
        );
    }

    #[test]
    fn rectangular_pattern_capped_instance_search_round_trips_without_instances() {
        let uncapped = construction(None);
        assert!(json::to_value(&uncapped)
            .unwrap()
            .get("instance_search_cap")
            .is_none());
        let mut wire = DesignRectangularPatternConstructionWire::from(uncapped);
        wire.instance_search_cap = Some(RectangularPatternSearchCap::ScannedBytes);
        let record = DesignRectangularPatternConstruction::try_from(wire.clone()).unwrap();
        assert_eq!(
            record.instance_search_cap(),
            Some(RectangularPatternSearchCap::ScannedBytes)
        );
        let value = json::to_value(&record).unwrap();
        assert_eq!(value["instance_search_cap"], "scanned-bytes");
        assert_eq!(
            json::from_value::<DesignRectangularPatternConstruction>(value).unwrap(),
            record
        );
        wire.instances = Some(components());
        assert!(DesignRectangularPatternConstruction::try_from(wire).is_err());
    }

    #[test]
    fn rectangular_pattern_directions_hold_one_record_per_active_direction() {
        let record = |record_index, displacement| super::DesignRectangularPatternDirection {
            record_index,
            selection_record_index: record_index + 3,
            selection_kind: 8,
            entity_kind: 8,
            origin: crate::test_support::reals([0.0, 0.0, 0.0]),
            origin_offset: 0,
            displacement: crate::test_support::reals(displacement),
            displacement_offset: 24,
            selection_identity: None,
        };
        let wire = |directions| DesignRectangularPatternConstructionWire {
            directions,
            ..DesignRectangularPatternConstructionWire::from(construction(None))
        };
        assert!(
            DesignRectangularPatternConstruction::try_from(wire(vec![record(20, [1.0, 0.0, 0.0])]))
                .is_ok()
        );
        assert!(DesignRectangularPatternConstruction::try_from(wire(vec![
            record(20, [1.0, 0.0, 0.0]),
            record(30, [0.0, 1.0, 0.0]),
        ]))
        .is_err());
        assert!(
            DesignRectangularPatternConstruction::try_from(wire(vec![record(20, [0.0, 0.0, 0.0])]))
                .is_err()
        );
    }
    #[test]
    fn directions_can_pick_entities_of_two_kinds() {
        let record =
            |record_index, entity_kind, displacement| super::DesignRectangularPatternDirection {
                record_index,
                selection_record_index: record_index + 3,
                selection_kind: 8,
                entity_kind,
                origin: crate::test_support::reals([0.0, 0.0, 0.0]),
                origin_offset: 0,
                displacement: crate::test_support::reals(displacement),
                displacement_offset: 24,
                selection_identity: None,
            };
        let wire = |directions| {
            let mut wire = DesignRectangularPatternConstructionWire {
                directions,
                ..DesignRectangularPatternConstructionWire::from(construction(None))
            };
            wire.v_count = 3;
            wire.v_extent = 1.0;
            wire
        };
        for (first, second) in [(10, 7), (7, 10), (10, 8), (7, 8), (8, 7)] {
            assert!(
                DesignRectangularPatternConstruction::try_from(wire(vec![
                    record(20, first, [1.0, 0.0, 0.0]),
                    record(30, second, [0.0, 1.0, 0.0]),
                ]))
                .is_ok(),
                "{first} and {second}"
            );
        }
    }

    #[test]
    fn rectangular_pattern_payload_direction_validates_wire_fields() {
        let mut wire = DesignRectangularPatternConstructionWire::from(construction(None));
        wire.v_count = 3;
        wire.v_extent = 1.9;
        wire.directions = vec![super::DesignRectangularPatternDirection {
            record_index: 20,
            selection_record_index: 23,
            selection_kind: 8,
            entity_kind: 7,
            origin: crate::test_support::reals([0.0; 3]),
            origin_offset: 25,
            displacement: crate::test_support::reals([2.0, 0.0, 0.0]),
            displacement_offset: 49,
            selection_identity: None,
        }];
        wire.secondary_direction = Some(crate::records::identity::Located {
            value: crate::test_support::reals([0.0, -3.0, 0.0]),
            offset: 63,
        });
        let record = DesignRectangularPatternConstruction::try_from(wire.clone()).unwrap();
        let encoded = json::to_value(&record).unwrap();
        for (field, value) in [
            ("entity_kind", 6),
            ("selection_kind", 9),
            ("selection_kind", 16),
        ] {
            let mut corrupt = encoded.clone();
            corrupt["directions"][0][field] = value.into();
            assert!(json::from_value::<DesignRectangularPatternConstruction>(corrupt).is_err());
        }
        let mut span = encoded.clone();
        span["directions"][0]["entity_kind"] = 8.into();
        span["directions"][0]["selection_kind"] = 16.into();
        span["directions"][0]["displacement"] = cadmpeg_core::json!([0.0, 0.0, 1.0]);
        assert!(json::from_value::<DesignRectangularPatternConstruction>(span).is_ok());
        let mut zero = encoded.clone();
        zero["secondary_direction"]["value"] = cadmpeg_core::json!([0.0, 0.0, 0.0]);
        assert!(json::from_value::<DesignRectangularPatternConstruction>(zero).is_err());
        let mut missing = encoded;
        missing["directions"] = cadmpeg_core::json!([]);
        assert!(json::from_value::<DesignRectangularPatternConstruction>(missing).is_err());
        let mut inactive_one = wire.clone();
        inactive_one.u_extent = 0.0;
        let record = DesignRectangularPatternConstruction::try_from(inactive_one).unwrap();
        assert_eq!(record.active_direction_count(), 1);
        assert_eq!(record.directions().len(), 1);
        assert!(record.secondary_direction().is_some());
        assert!(json::from_value::<DesignRectangularPatternConstruction>(
            json::to_value(&record).unwrap()
        )
        .is_ok());
        wire.v_count = 1;
        wire.v_extent = 0.0;
        assert!(DesignRectangularPatternConstruction::try_from(wire).is_err());
    }
}

/// Type GUID and version of the `PathPattern` settings record.
pub(crate) const PATH_PATTERN_SETTINGS_TYPE: (&str, u32) =
    ("BE1FB171-D98A-4A4D-99C2-3738627CF79C", 4);
/// Type GUID and version of the `PathPattern` path-start record.
pub(crate) const PATH_PATTERN_START_TYPE: (&str, u32) = ("69EE2FA7-BCC7-449E-9CA9-976CEFDFED44", 3);

/// Fixed settings of a `PathPattern` scope, from its settings record and its
/// path-start record.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignPathPatternSettings {
    #[doc = "The scope reference table places both parameter owners before its seed group."]
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) reordered_owners: bool,
    /// The controls are read directly after the fixed settings, and the lists or
    /// the owner references of the record do not agree with this place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) assumed_frame: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_settings_index"
    )]
    pub(crate) settings_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_settings_offset"
    )]
    pub(crate) settings_byte_offset: Option<u64>,
    /// The distance parameter is the total extent; otherwise it is the
    /// spacing between adjacent instances.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_total_extent"
    )]
    pub(crate) total_extent: Option<Located<bool>>,
    /// The instances run against the path direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_flipped"
    )]
    pub(crate) flipped: Option<Located<bool>>,
    /// Each instance follows the path direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_path_oriented"
    )]
    pub(crate) path_oriented: Option<Located<bool>>,
    /// The instances lie on both sides of the pattern start point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_symmetric"
    )]
    pub(crate) symmetric: Option<Located<bool>>,
    /// Compute option: `0` Optimized, `1` Identical, `2` Adjust.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_compute_option"
    )]
    pub(crate) compute_option: Option<Located<u32>>,
    /// Signed distance from the seed to the first instance in the run
    /// direction, in centimetres.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_first_distance"
    )]
    pub(crate) first_distance: Option<Located<FiniteReal>>,
    /// Part of the path length behind the pattern start point in the run
    /// direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_start_fraction"
    )]
    pub(crate) start_fraction: Option<Located<FiniteReal>>,
    /// Path group named by the settings record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_path_group_record_index"
    )]
    pub(crate) path_group_record_index: Option<u32>,
    /// Path-start record in the scope reference table.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_start_record_index"
    )]
    pub(crate) start_record_index: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_start_frame_end"
    )]
    pub(crate) start_frame_end: Option<u64>,
    /// Path parameter of the pattern start point.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_path_pattern_start_parameter"
    )]
    pub(crate) start_parameter: Option<Located<FiniteReal>>,
}

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_settings_index,
    u32,
    "settings_record_index"
);
cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_settings_offset,
    u64,
    "settings_byte_offset"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_total_extent,
    Located<bool>,
    "total_extent"
);

cadmpeg_core::named_optional_field!(deserialize_path_pattern_flipped, Located<bool>, "flipped");

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_symmetric,
    Located<bool>,
    "symmetric"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_compute_option,
    Located<u32>,
    "compute_option"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_first_distance,
    Located<FiniteReal>,
    "first_distance"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_start_fraction,
    Located<FiniteReal>,
    "start_fraction"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_path_oriented,
    Located<bool>,
    "path_oriented"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_path_group_record_index,
    u32,
    "path_group_record_index"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_start_record_index,
    u32,
    "start_record_index"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_start_frame_end,
    u64,
    "start_frame_end"
);

cadmpeg_core::named_optional_field!(
    deserialize_path_pattern_start_parameter,
    Located<FiniteReal>,
    "start_parameter"
);
