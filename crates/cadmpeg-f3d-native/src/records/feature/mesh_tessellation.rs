// SPDX-License-Identifier: Apache-2.0
//! The stored operands and selector of a mesh tessellation.

use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_count, u32, "operand_count");
cadmpeg_core::named_optional_field!(deserialize_quads, bool, "quads");
cadmpeg_core::named_optional_field!(deserialize_refinement, u8, "refinement");
cadmpeg_core::named_optional_field!(deserialize_group, u32, "group");
cadmpeg_core::named_optional_field!(deserialize_body, u32, "body");

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignMeshTessellation {
    pub owners: [Option<u32>; 4],
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    pub operand_count: Option<u32>,
    pub operands: Vec<Option<DesignMeshTessellationOperand>>,
    /// The operation joins triangle pairs into quads.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_quads"
    )]
    pub quads: Option<bool>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_refinement"
    )]
    pub refinement: Option<u8>,
    pub deviations: Vec<(String, u32)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignMeshTessellationOperand {
    pub record_index: u32,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    pub group: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_body"
    )]
    pub body: Option<u32>,
}
