// SPDX-License-Identifier: Apache-2.0
//! The profile normal of an Extrude scope that points against its Sketch.

use cadmpeg_ir::math::Vector3;
use serde::{Deserialize, Serialize};

/// The side of the Sketch on which the stored caps of an Extrude lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum DesignExtrudeCapSide {
    /// The side that the signed distance gives on the z axis of the Sketch.
    WithSketch,
    /// The other side.
    AgainstSketch,
}

cadmpeg_core::named_optional_field!(deserialize_caps, DesignExtrudeCapSide, "caps");

/// The unit profile normal of an Extrude scope without a direction reversal,
/// where it is opposite to the z axis of the Sketch and the placement of the
/// component of the Sketch does not turn that axis onto it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignExtrudeOpposedNormal {
    pub(crate) normal: Vector3,
    /// Byte offset of `normal`.
    pub(crate) normal_offset: u64,
    /// Where the caps of the state that the Extrude makes lie, if they show
    /// one side.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_caps"
    )]
    pub(crate) caps: Option<DesignExtrudeCapSide>,
}
