// SPDX-License-Identifier: Apache-2.0
//! The controls of a `Rib` or `Web` scope.

use crate::records::identity::Located;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_extended, Located<bool>, "extended");
cadmpeg_core::named_optional_field!(deserialize_depth_owner, Located<u32>, "depth_owner");

/// One entry of the curve list of a `Rib` or `Web` scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRibCurve {
    /// The record index of the sketch curve.
    pub(crate) curve: Located<u64>,
    /// The flag byte of the entry (DR-1250).
    pub(crate) flag: Located<bool>,
}

rewrite_native_record!(DesignRibCurve, []; { curve, flag });

/// The prefix of a `Rib` or `Web` scope: its profile, its wall controls, the
/// owner records of its values, and the body it joins.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignRibOperation {
    /// The listed profile sketch curves.
    pub(crate) curves: Vec<DesignRibCurve>,
    /// The profile groups, one per curve chain.
    pub(crate) profile_groups: Vec<Located<u32>>,
    /// The wall grows toward the other side of the curves.
    pub(crate) flipped: Located<bool>,
    /// The thickness lies equally on both sides of the profile.
    pub(crate) symmetric: Located<bool>,
    /// Wall-control bytes 0, 2, and 4 (DR-1250).
    pub(crate) wall_controls: [Located<bool>; 3],
    /// A `Web` extends the open ends of its curves until they meet material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_extended"
    )]
    pub(crate) extended: Option<Located<bool>>,
    /// The owner record of the depth; absent where the wall grows to the next
    /// material.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_depth_owner"
    )]
    pub(crate) depth_owner: Option<Located<u32>>,
    pub(crate) draft_owner: Located<u32>,
    pub(crate) fillet_owner: Located<u32>,
    pub(crate) thickness_owner: Located<u32>,
    /// The group of the body that the wall joins.
    pub(crate) body_group: Located<u32>,
}

rewrite_native_record!(DesignRibOperation, []; {
    curves,
    profile_groups,
    flipped,
    symmetric,
    wall_controls,
    extended,
    depth_owner,
    draft_owner,
    fillet_owner,
    thickness_owner,
    body_group
});
