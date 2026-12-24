// SPDX-License-Identifier: Apache-2.0
//! Chamfer set records that a parameter-owned `Chamfer` scope names in its prefix.

use super::fixed_parameters::DesignFixedChamferParameters;
use serde::{Deserialize, Serialize};

/// Operation data of a `Chamfer` scope: fixed scalar lanes or the chamfer sets of its prefix.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesignChamferScope {
    pub(crate) fixed: Option<DesignFixedChamferParameters>,
    pub(crate) sets: Option<DesignChamferSetList>,
    pub(crate) specification: Option<DesignChamferSpecification>,
}

/// The one specification that the prefix of a `Chamfer` scope stores in place
/// of a set list. The form has no field for a reversal of the setback side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignChamferSpecification {
    /// Parameter owners of the specification.
    pub(crate) spec: DesignChamferSetSpec,
    /// Construction-operand groups that take the specification.
    pub(crate) group_record_indices: Vec<u32>,
}

/// Ordered chamfer sets named by the prefix of a `Chamfer` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignChamferSetListWire")]
pub(crate) struct DesignChamferSetList {
    /// Byte run before the entry run.
    pub(crate) form: DesignChamferSetListForm,
    /// Corner treatment where edges of the list meet.
    pub(crate) corner_type: DesignChamferCornerType,
    /// Key of each entry of the prefix entry run, in stored order.
    pub(crate) entry_keys: Vec<u64>,
    /// Chamfer sets in prefix order.
    pub(crate) sets: Vec<DesignChamferSet>,
}

impl DesignChamferSetList {
    /// Number of entries in the prefix entry run.
    pub(crate) fn entry_count(&self) -> Option<u32> {
        u32::try_from(self.entry_keys.len()).ok()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignChamferSetListWire {
    form: DesignChamferSetListForm,
    corner_type: DesignChamferCornerType,
    entry_keys: Vec<u64>,
    sets: Vec<DesignChamferSet>,
}

impl TryFrom<DesignChamferSetListWire> for DesignChamferSetList {
    type Error = &'static str;

    fn try_from(wire: DesignChamferSetListWire) -> Result<Self, Self::Error> {
        if wire.sets.is_empty() || wire.entry_keys.is_empty() {
            return Err("a chamfer set list names at least one set and one entry");
        }
        if wire.entry_keys.first() == Some(&0)
            || wire.entry_keys.windows(2).any(|pair| pair[0] >= pair[1])
            || u32::try_from(wire.entry_keys.len()).is_err()
        {
            return Err("chamfer entry keys are positive and strictly increasing");
        }
        Ok(Self {
            form: wire.form,
            corner_type: wire.corner_type,
            entry_keys: wire.entry_keys,
            sets: wire.sets,
        })
    }
}

/// Corner treatment of a `Chamfer` scope, stored as `u32` 1, 2, or 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignChamferCornerType {
    /// Value 1.
    Chamfer,
    /// Value 2.
    Miter,
    /// Value 3.
    Blend,
}

/// Byte run before the entry run of a `Chamfer` scope prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignChamferSetListForm {
    /// `00 01`.
    Current,
    /// `01`.
    Compact,
    /// `00`.
    CompactZero,
}

/// One chamfer set record: an edge group and the owners of its dimensional specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignChamferSet {
    /// Indexed record of the set.
    pub(crate) record_index: u32,
    /// Byte offset of the set's primary indexed header.
    pub(crate) byte_offset: u64,
    /// Frame length up to the set's paired indexed header.
    pub(crate) frame_length: u64,
    /// Construction-operand group of the scope that this set treats.
    pub(crate) group_record_index: u32,
    /// Face-role construction-operand group whose faces add to the set's selection.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_group_record_index"
    )]
    pub(crate) face_group_record_index: Option<u32>,
    /// Parameter owners of the set's dimensional specification.
    pub(crate) spec: DesignChamferSetSpec,
    /// Indexed record referenced after the fixed words.
    pub(crate) auxiliary_record_index: u32,
    /// Number of prefix entries that name this set.
    pub(crate) entry_count: u32,
    /// Edge-set tangent-chain flag.
    pub(crate) tangent_chain: bool,
    /// Distance-angle setback-side reversal.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) distance_reversed: bool,
}

cadmpeg_core::named_optional_field!(
    deserialize_face_group_record_index,
    u32,
    "face_group_record_index"
);

/// Parameter owners of one chamfer set's dimensional specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignChamferSetSpec {
    /// Owner of the one equal distance.
    EqualDistance {
        /// Distance parameter owner record.
        distance_owner_record_index: u32,
    },
    /// Owners of the first-face and second-face distances.
    TwoDistances {
        /// First distance parameter owner record.
        first_owner_record_index: u32,
        /// Second distance parameter owner record.
        second_owner_record_index: u32,
    },
    /// Owners of the distance and the angle.
    DistanceAngle {
        /// Distance parameter owner record.
        distance_owner_record_index: u32,
        /// Angle parameter owner record.
        angle_owner_record_index: u32,
    },
}

mod identity_rewrite;
