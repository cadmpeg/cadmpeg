// SPDX-License-Identifier: Apache-2.0
//! The mesh that a `Mesh` scope stores in its Design stream.

use serde::{Deserialize, Serialize};

/// A `Mesh` scope and the triangle mesh that its mesh record stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesignInlineMesh {
    /// Globally unique deterministic identifier for this native record.
    pub id: String,
    /// Record index of the owning `Mesh` scope.
    pub scope_record_index: u32,
    /// Record index of the mesh record.
    pub record_index: u32,
    /// Byte offset of the mesh record in its Design `BulkStream`.
    pub byte_offset: u64,
    /// Neutral tessellation of the mesh.
    pub tessellation_id: String,
}

impl crate::records::feature::scope::DesignParameterScope {
    pub fn stores_inline_mesh(&self) -> bool {
        self.kind_name() == "Mesh"
    }
}
