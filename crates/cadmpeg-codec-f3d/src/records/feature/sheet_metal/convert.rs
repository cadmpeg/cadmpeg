// SPDX-License-Identifier: Apache-2.0
//! What a design stores about a conversion of a solid to sheet metal.

use crate::records::identity::Located;
use crate::records::sheet_metal_settings::DesignRuleReliefs;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveReal};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignConvertOperation {
    /// Whether the point pick selects by the recipe of the first face group.
    pub(crate) point_pick_repeats_first_face: bool,
    /// The one rule of the design that a conversion made.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rule"
    )]
    pub(crate) rule: Option<DesignConvertRule>,
}

/// A sheet-metal rule record, its lengths in centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignConvertRule {
    pub(crate) record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_thickness"
    )]
    pub(crate) thickness: Option<Located<PositiveReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_bend_radius"
    )]
    pub(crate) bend_radius: Option<Located<NonNegativeReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_k_factor"
    )]
    pub(crate) k_factor: Option<Located<FiniteReal>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reliefs"
    )]
    pub(crate) reliefs: Option<DesignRuleReliefs>,
    /// The display name of the rule.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub(crate) name: Option<String>,
    /// Whether the bend radius, the K factor and the reliefs come from a version-0 rule.
    #[serde(default)]
    pub(crate) values_assumed: bool,
}

cadmpeg_core::named_optional_field!(deserialize_rule, DesignConvertRule, "rule");
cadmpeg_core::named_optional_field!(deserialize_thickness, Located<PositiveReal>, "thickness");
cadmpeg_core::named_optional_field!(
    deserialize_bend_radius,
    Located<NonNegativeReal>,
    "bend_radius"
);
cadmpeg_core::named_optional_field!(deserialize_k_factor, Located<FiniteReal>, "k_factor");
cadmpeg_core::named_optional_field!(deserialize_reliefs, DesignRuleReliefs, "reliefs");
cadmpeg_core::named_optional_field!(deserialize_name, String, "name");

rewrite_native_scalar!(DesignConvertOperation);
