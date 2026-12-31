// SPDX-License-Identifier: Apache-2.0
//! Chamfer set records that a parameter-owned `Chamfer` scope names in its prefix.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::fixed_parameters::DesignFixedChamferParameters;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct DesignChamferScope {
    pub fixed: Option<DesignFixedChamferParameters>,
    pub sets: Option<DesignChamferSetList>,
    pub specification: Option<DesignChamferSpecification>,
}

/// The one specification that the prefix of a `Chamfer` scope stores in place
/// of a set list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignChamferSpecification {
    /// Parameter owners of the specification.
    pub spec: DesignChamferSetSpec,
    /// Construction-operand group that takes the specification.
    pub group_record_index: u32,
}

/// Ordered chamfer sets named by the prefix of a `Chamfer` scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignChamferSetListWire")]
pub struct DesignChamferSetList {
    /// Corner treatment where edges of the list meet.
    pub corner_type: DesignChamferCornerType,
    /// Flag byte before the entry count.
    pub flag: bool,
    /// Key of each entry of the prefix entry run, in stored order. The run can be empty.
    pub entry_keys: Vec<u64>,
    /// Chamfer sets in prefix order.
    pub sets: Vec<DesignChamferSet>,
}

impl DesignChamferSetList {
    pub fn entry_count(&self) -> Option<u32> {
        u32::try_from(self.entry_keys.len()).ok()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DesignChamferSetListWire {
    corner_type: DesignChamferCornerType,
    flag: bool,
    entry_keys: Vec<u64>,
    sets: Vec<DesignChamferSet>,
}

impl TryFrom<DesignChamferSetListWire> for DesignChamferSetList {
    type Error = &'static str;

    fn try_from(wire: DesignChamferSetListWire) -> Result<Self, Self::Error> {
        if wire.sets.is_empty() {
            return Err("a chamfer set list names at least one set");
        }
        if wire
            .sets
            .iter()
            .any(|set| (set.entry_count == 0) != wire.entry_keys.is_empty())
        {
            return Err("each chamfer set has an entry unless the entry run is empty");
        }
        if wire.sets.iter().any(|set| set.group().is_none()) {
            return Err("a chamfer set names an edge group or a face group");
        }
        if wire.entry_keys.first() == Some(&0)
            || wire.entry_keys.windows(2).any(|pair| pair[0] >= pair[1])
            || u32::try_from(wire.entry_keys.len()).is_err()
        {
            return Err("chamfer entry keys are positive and strictly increasing");
        }
        Ok(Self {
            corner_type: wire.corner_type,
            flag: wire.flag,
            entry_keys: wire.entry_keys,
            sets: wire.sets,
        })
    }
}

/// Corner treatment of a `Chamfer` scope, stored as `u32` 1, 2, or 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignChamferCornerType {
    /// Value 1.
    Chamfer,
    /// Value 2.
    Miter,
    /// Value 3.
    Blend,
}

/// One chamfer set record: an edge group and the owners of its dimensional specification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignChamferSet {
    /// Indexed record of the set.
    pub record_index: u32,
    /// Byte offset of the set's primary indexed header.
    pub byte_offset: u64,
    /// Frame length up to the set's paired indexed header.
    pub frame_length: u64,
    /// Edge construction-operand group of the scope that this set treats.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group_record_index"
    )]
    pub group_record_index: Option<u32>,
    /// Face-role construction-operand group whose faces add to the set's selection.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_group_record_index"
    )]
    pub face_group_record_index: Option<u32>,
    /// Parameter owners of the set's dimensional specification.
    pub spec: DesignChamferSetSpec,
    /// Indexed record referenced after the no-result and rolled-back flags.
    pub auxiliary_record_index: u32,
    /// Number of prefix entries that name this set.
    pub entry_count: u32,
    /// Edge-set tangent-chain flag.
    pub tangent_chain: bool,
    /// Setback-side reversal; `None` when the frame stores one flag byte.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_distance_reversed"
    )]
    pub distance_reversed: Option<bool>,
    /// No-result flag of the item level.
    pub no_result: bool,
    /// Rolled-back flag of the item level.
    pub rolled_back: bool,
}

impl DesignChamferSet {
    pub fn group(&self) -> Option<u32> {
        self.group_record_index.or(self.face_group_record_index)
    }
}

cadmpeg_core::named_optional_field!(deserialize_group_record_index, u32, "group_record_index");
cadmpeg_core::named_optional_field!(deserialize_distance_reversed, bool, "distance_reversed");

cadmpeg_core::named_optional_field!(
    deserialize_face_group_record_index,
    u32,
    "face_group_record_index"
);

/// Parameter owners of one chamfer set's dimensional specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DesignChamferSetSpec {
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct ChamferSetLayout {
    pub reversal_byte: bool,
    pub item_byte: bool,
}

impl ChamferSetLayout {
    /// The layout that `f3d.md` states.
    pub const STATED: Self = Self {
        reversal_byte: true,
        item_byte: true,
    };
    pub const WITHOUT_ITEM_BYTE: Self = Self {
        item_byte: false,
        ..Self::STATED
    };
    pub const WITHOUT_BOTH_BYTES: Self = Self {
        reversal_byte: false,
        item_byte: false,
    };
    pub const ALL: [Self; 4] = [
        Self::STATED,
        Self::WITHOUT_ITEM_BYTE,
        Self::WITHOUT_BOTH_BYTES,
        Self {
            reversal_byte: false,
            ..Self::STATED
        },
    ];

    pub fn frame_length(self, set: &DesignChamferSet) -> u64 {
        const REFERENCE: u64 = 11;
        const REQUIRED: u64 = 3 * REFERENCE;
        const VALUES: u64 = 4 + 1 + 4 + 2 + 1;
        const BASE: u64 =
            cadmpeg_core::decode::u64_from_index(crate::layout::chamfer_set_head::LEN)
                + REQUIRED
                + VALUES;
        const NULLABLE_TOTALS: [u64; 5] = [
            BASE + 4,
            BASE + 3 + REFERENCE,
            BASE + 2 + 2 * REFERENCE,
            BASE + 1 + 3 * REFERENCE,
            BASE + 4 * REFERENCE,
        ];
        const NULLABLE_PLUS_ONE: [u64; 5] = [
            BASE + 5,
            BASE + 4 + REFERENCE,
            BASE + 3 + 2 * REFERENCE,
            BASE + 2 + 3 * REFERENCE,
            BASE + 1 + 4 * REFERENCE,
        ];
        const NULLABLE_PLUS_TWO: [u64; 5] = [
            BASE + 6,
            BASE + 5 + REFERENCE,
            BASE + 4 + 2 * REFERENCE,
            BASE + 3 + 3 * REFERENCE,
            BASE + 2 + 4 * REFERENCE,
        ];
        let (angle, second) = match set.spec {
            DesignChamferSetSpec::EqualDistance { .. } => (false, false),
            DesignChamferSetSpec::TwoDistances { .. } => (false, true),
            DesignChamferSetSpec::DistanceAngle { .. } => (true, false),
        };
        let present = [
            angle,
            second,
            set.group_record_index.is_some(),
            set.face_group_record_index.is_some(),
        ]
        .into_iter()
        .filter(|&present| present)
        .count();
        match (self.reversal_byte, self.item_byte) {
            (false, false) => NULLABLE_TOTALS[present],
            (true, false) | (false, true) => NULLABLE_PLUS_ONE[present],
            (true, true) => NULLABLE_PLUS_TWO[present],
        }
    }
}
