// SPDX-License-Identifier: Apache-2.0
//! The profile of an Extrude whose Sketch is absent, and the regions of its lost
//! profile members, as its stored step shows them.

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point3, Vector3};
use serde::{Deserialize, Serialize};

/// The profile plane of an Extrude and the regions on it that the Extrude
/// takes, read from the B-rep states before and after it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeCapProfile {
    /// The point of the profile plane that is nearest to the design origin.
    pub origin: Point3,
    /// The unit profile normal of the scope.
    pub normal: Vector3,
    pub u_axis: Vector3,
    pub regions: Vec<DesignExtrudeCapRegion>,
}

/// The regions of the lost members of a profile group, which the stored step
/// shows beside the regions of the other members.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeLostMembers {
    /// The plane of the profile, and one region for each of `record_indices`.
    pub shown: DesignExtrudeCapProfile,
    /// The record of the member that selects each region.
    pub record_indices: Vec<u32>,
}

/// One region of the profile, in the coordinates of the profile plane.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeCapRegion {
    /// The curves of the outer loop, in loop order.
    pub outer: Vec<DesignExtrudeCapCurve>,
    /// The curves of each hole, in loop order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub holes: Vec<Vec<DesignExtrudeCapCurve>>,
}

/// One curve of a loop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignExtrudeCapCurve {
    pub curve: PlanarCurve,
    /// Whether the loop runs against the parameter direction of the curve.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reversed: bool,
}

impl DesignExtrudeCapRegion {
    /// The outer loop and the holes.
    pub fn loops(&self) -> impl Iterator<Item = &[DesignExtrudeCapCurve]> {
        std::iter::once(self.outer.as_slice()).chain(self.holes.iter().map(Vec::as_slice))
    }
}
