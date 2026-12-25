// SPDX-License-Identifier: Apache-2.0
//! The controls of a `Rib` or `Web` scope.

use crate::records::identity::Located;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_extended, Located<bool>, "extended");
cadmpeg_core::named_optional_field!(deserialize_depth_owner, Located<u32>, "depth_owner");

/// One entry of the curve list of a `Rib` or `Web` scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignRibCurve {
    /// The record index of the sketch curve.
    pub curve: Located<u64>,
    /// The flag byte of the entry (DR-1250).
    pub flag: Located<bool>,
}

/// The prefix of a `Rib` or `Web` scope: its profile, its wall controls, the
/// owner records of its values, and the body it joins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignRibOperation {
    /// The listed profile sketch curves.
    pub curves: Vec<DesignRibCurve>,
    /// The profile groups, one per curve chain.
    pub profile_groups: Vec<Located<u32>>,
    /// The wall grows toward the other side of the curves.
    pub flipped: Located<bool>,
    /// The thickness lies equally on both sides of the profile.
    pub symmetric: Located<bool>,
    /// Wall-control bytes 0, 2, and 4 (DR-1250).
    pub wall_controls: [Located<bool>; 3],
    /// A `Web` extends the open ends of its curves until they meet material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extended"
    )]
    pub extended: Option<Located<bool>>,
    /// The owner record of the depth; absent where the wall grows to the next
    /// material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_depth_owner"
    )]
    pub depth_owner: Option<Located<u32>>,
    pub draft_owner: Located<u32>,
    pub fillet_owner: Located<u32>,
    pub thickness_owner: Located<u32>,
    /// The group of the body that the wall joins.
    pub body_group: Located<u32>,
}
