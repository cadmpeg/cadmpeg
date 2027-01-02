// SPDX-License-Identifier: Apache-2.0
//! The profile normal of an Extrude scope that points against its Sketch.

use cadmpeg_ir::math::Vector3;
use serde::{Deserialize, Serialize};

/// The side of the Sketch on which the stored caps of an Extrude, or the walls
/// of a through-all cut, lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DesignExtrudeCapSide {
    /// The side that the signed distance or the through-all travel gives on the
    /// z axis of the Sketch.
    WithSketch,
    /// The other side.
    AgainstSketch,
}

cadmpeg_core::named_optional_field!(deserialize_caps, DesignExtrudeCapSide, "caps");

/// The unit profile normal of an Extrude scope without a direction reversal,
/// where it is opposite to the z axis of the Sketch and the placement of the
/// component of the Sketch does not turn that axis onto it, or the unit
/// profile normal of a one-sided through-all cut whose walls do not show that it
/// runs along that axis.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeOpposedNormal {
    pub normal: Vector3,
    /// Byte offset of `normal`.
    pub normal_offset: u64,
    /// Where the caps or the walls of the state that the Extrude makes lie, if
    /// they show one side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_caps"
    )]
    pub caps: Option<DesignExtrudeCapSide>,
}
