// SPDX-License-Identifier: Apache-2.0
//! Stored source groups and body references of mesh operations.

use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(deserialize_wrapper, u32, "wrapper");
cadmpeg_core::named_optional_field!(deserialize_group, u32, "group");
cadmpeg_core::named_optional_field!(deserialize_count, u32, "declared_count");

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignMeshSource {
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_wrapper"
    )]
    pub(crate) wrapper: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_group"
    )]
    pub(crate) group: Option<u32>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_count"
    )]
    pub(crate) declared_count: Option<u32>,
    pub(crate) members: Vec<u32>,
    pub(crate) bodies: Vec<u32>,
    /// The two selection words of each member; absent where the member tail
    /// has another form.
    pub(crate) selections: Vec<Option<[u32; 2]>>,
    pub(crate) complete: bool,
}

rewrite_native_record!(DesignMeshSource, []; {wrapper, group, declared_count, members, bodies, complete});
