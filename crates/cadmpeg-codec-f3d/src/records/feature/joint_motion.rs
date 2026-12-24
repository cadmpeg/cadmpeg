// SPDX-License-Identifier: Apache-2.0
//! The motion of an assembly joint: its freedoms and its limits.

use crate::records::identity::Located;
use cadmpeg_core::nonblank_literal;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::ops::shared::JointMotion;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_limits, DesignJointLimitLanes, "limits");
cadmpeg_core::named_optional_field!(deserialize_entry_maximum, f64, "maximum");
cadmpeg_core::named_optional_field!(deserialize_entry_value, f64, "value");
cadmpeg_core::named_optional_field!(deserialize_expression, NonBlankString, "expression");
cadmpeg_core::named_optional_field!(deserialize_rest, DesignJointRest, "rest");
cadmpeg_core::named_optional_field!(deserialize_activation, DesignJointActivation, "activation");
cadmpeg_core::named_optional_field!(deserialize_locked, Located<bool>, "locked");

/// The freedoms and limits of one assembly joint, read from its motion record
/// and its joint record, or from the freedom lanes of a joint record that has
/// no motion record. A motion without freedoms is that of a rigid joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointMotion {
    /// Globally unique deterministic identifier for this native motion.
    pub(crate) id: String,
    /// Record index of the joint record.
    pub(crate) joint_record_index: u32,
    /// Byte offset of the joint record's primary header.
    pub(crate) joint_byte_offset: u64,
    /// Record index of the motion record holding the freedom entries.
    pub(crate) motion_record_index: u32,
    /// Byte offset of the motion record's primary header.
    pub(crate) motion_byte_offset: u64,
    /// Freedom codes in record order, each at the offset of its code.
    pub(crate) freedoms: Vec<Located<u32>>,
    /// The word before each freedom code and the values around it, one per
    /// freedom in the same order. Empty when every entry stores word `3` and
    /// π.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) entry_words: Vec<DesignJointFreedomWord>,
    /// The limits and the rest of each freedom, one per freedom in the same
    /// order, from the lanes of the joint record: `None` for a freedom whose
    /// lane is absent or refused. Empty when the joint record stores no lanes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) lanes: Vec<Option<DesignJointLimitLanes>>,
    /// The motion records of the other occurrences of the joint whose entry
    /// words differ from `entry_words`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) instances: Vec<DesignJointInstance>,
    /// For a joint record that states its freedoms itself, a self-reference
    /// opens a lane that is truncated or fails a gate: a flag byte above `1`,
    /// a non-finite value, a code above `8`, or no u32 `1` before it. The
    /// lanes that read are kept in `freedoms`; the motion is not decoded.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) lanes_malformed: bool,
    /// The limit lanes after the first self-reference of the joint record that
    /// opens a lane, or after the first one where none does: those of the first
    /// freedom.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_limits"
    )]
    pub(crate) limits: Option<DesignJointLimitLanes>,
    /// The lock, suppression, and light-bulb bytes of a motion record whose
    /// layout states them.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_activation"
    )]
    pub(crate) activation: Option<DesignJointActivation>,
}

/// What one freedom code of a joint leaves free, in the stored connector
/// frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FreeAxis {
    Rotation(FrameAxis),
    Translation(FrameAxis),
    /// The pitch, yaw, or roll of a ball joint. The motion record does not
    /// state its direction.
    Ball,
}

impl FreeAxis {
    pub(crate) fn of(code: u32) -> Option<Self> {
        Some(match code {
            0 => Self::Rotation(FrameAxis::X),
            1 => Self::Rotation(FrameAxis::Y),
            2 => Self::Rotation(FrameAxis::Z),
            3..=5 => Self::Ball,
            6 => Self::Translation(FrameAxis::X),
            7 => Self::Translation(FrameAxis::Y),
            8 => Self::Translation(FrameAxis::Z),
            _ => return None,
        })
    }
}

impl DesignJointMotion {
    /// The kind of motion that the freedom codes state together.
    pub(crate) fn kind(&self) -> JointMotion {
        use FreeAxis::{Rotation, Translation};
        let codes = self
            .freedoms
            .iter()
            .map(|code| code.value)
            .collect::<Vec<_>>();
        let listed = || {
            codes
                .iter()
                .map(u32::to_string)
                .collect::<Vec<_>>()
                .join(",")
        };
        if self.lanes_malformed {
            return JointMotion::Native(nonblank_literal!("f3d:freedom:malformed:{}", listed()));
        }
        let axes = codes
            .iter()
            .map(|code| FreeAxis::of(*code))
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default();
        match (axes.as_slice(), codes.as_slice()) {
            (_, []) => JointMotion::Rigid,
            ([Rotation(axis)], _) => JointMotion::Revolute { axis: *axis },
            ([Translation(axis)], _) => JointMotion::Slider { axis: *axis },
            ([Rotation(axis), Translation(slide)], _) if axis == slide => {
                JointMotion::Cylindrical { axis: *axis }
            }
            ([Rotation(axis), Translation(slide)], _) => JointMotion::PinSlot {
                axis: *axis,
                slide: *slide,
            },
            ([Rotation(axis), Translation(first), Translation(second)], _)
                if axis != first && axis != second && first != second =>
            {
                JointMotion::Planar { axis: *axis }
            }
            (_, [3, 4, 5]) => JointMotion::Ball,
            _ => JointMotion::Native(nonblank_literal!("f3d:freedom:{}", listed())),
        }
    }
}

/// The entry words of the motion record of a further occurrence of a joint.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointInstance {
    /// Record index of the motion record.
    pub(crate) motion_record_index: u32,
    /// Byte offset of the motion record's primary header.
    pub(crate) motion_byte_offset: u64,
    /// The word of each freedom entry with the values around it. Empty when
    /// every entry stores word `3` and π.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) entry_words: Vec<DesignJointFreedomWord>,
}

/// The lock byte of a joint's freedom entries and the suppression and
/// light-bulb bytes of its motion record's suffix.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointActivation {
    /// Whether the joint is locked, at the lock byte of the first freedom
    /// entry. A rigid joint stores no entry.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_locked"
    )]
    pub(crate) locked: Option<Located<bool>>,
    /// The joint is suppressed.
    pub(crate) suppressed: Located<bool>,
    /// The joint's light bulb is on.
    pub(crate) light_bulb: Located<bool>,
}

/// The two limit flags and the maximum and minimum after a joint record's
/// self-reference, with its rest flag and rest value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointLimitLanes {
    /// Byte offset of the first of the two flag bytes.
    pub(crate) flags_offset: u64,
    /// The first flag byte, `0` or `1`.
    pub(crate) first_flag: u8,
    /// The second flag byte, `0` or `1`.
    pub(crate) second_flag: u8,
    /// Maximum, in the freedom's internal unit.
    pub(crate) maximum: f64,
    /// Minimum, in the freedom's internal unit.
    pub(crate) minimum: f64,
    /// Byte offset of the maximum; the minimum follows it.
    pub(crate) values_offset: u64,
    /// The rest flag and rest value, when either is nonzero.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rest"
    )]
    pub(crate) rest: Option<DesignJointRest>,
    /// The stored rest flag or value is invalid or incomplete.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) rest_malformed: bool,
}

impl DesignJointLimitLanes {
    /// Whether a limit flag or the rest flag is set.
    pub(crate) fn is_set(&self) -> bool {
        self.first_flag != 0
            || self.second_flag != 0
            || self.rest.is_some_and(|rest| rest.flag != 0)
    }
}

/// The rest flag byte after a joint record's two limit flags, and the f64
/// rest value after its minimum.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointRest {
    /// The rest flag byte, `0` or `1`.
    pub(crate) flag: u8,
    /// Rest value, in the freedom's internal unit.
    pub(crate) value: f64,
}

/// The word of a freedom entry that its expression drives to a value.
const DRIVEN_WORD: u32 = 2;

/// The u32 word before a freedom entry's code, with the f64 values around it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignJointFreedomWord {
    /// The u32 word: `3` in an entry that is not driven.
    pub(crate) word: u32,
    /// The f64 before the word, when it is not π: the maximum of a limited
    /// rotation, in radians.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entry_maximum"
    )]
    pub(crate) maximum: Option<f64>,
    /// The f64 after the code, when the word is not `3`: the value that the
    /// freedom is driven to, in the freedom's internal unit.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_entry_value"
    )]
    pub(crate) value: Option<f64>,
    /// The expression that drives the freedom.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_expression"
    )]
    pub(crate) expression: Option<NonBlankString>,
}

impl DesignJointFreedomWord {
    /// The value that an expression drives the freedom to, in the freedom's
    /// internal unit.
    pub(crate) fn driven_value(&self) -> Option<f64> {
        self.value.filter(|_| self.word == DRIVEN_WORD)
    }
}
