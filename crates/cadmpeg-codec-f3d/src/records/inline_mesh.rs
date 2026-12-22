// SPDX-License-Identifier: Apache-2.0
//! The mesh that a `Mesh` scope stores in its Design stream.

use serde::{Deserialize, Serialize};

/// A `Mesh` scope and the triangle mesh that its mesh record stores.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignInlineMesh {
    /// Globally unique deterministic identifier for this native record.
    pub(crate) id: String,
    /// Record index of the owning `Mesh` scope.
    pub(crate) scope_record_index: u32,
    /// Record index of the mesh record.
    pub(crate) record_index: u32,
    /// Byte offset of the mesh record in its Design `BulkStream`.
    pub(crate) byte_offset: u64,
    /// Neutral tessellation of the mesh.
    pub(crate) tessellation_id: String,
}

impl crate::records::feature::scope::DesignParameterScope {
    /// Whether this is a `Mesh` scope, which stores its mesh in its Design
    /// stream.
    pub(crate) fn stores_inline_mesh(&self) -> bool {
        self.kind_name() == "Mesh"
    }
}

rewrite_native_record!(DesignInlineMesh, []; {
    id,
    scope_record_index,
    record_index,
    byte_offset,
    tessellation_id
});
