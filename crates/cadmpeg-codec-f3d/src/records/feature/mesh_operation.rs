// SPDX-License-Identifier: Apache-2.0
//! The stored settings and geometry states of a mesh operation.

use serde::{Deserialize, Serialize};

/// The scope fields of one mesh operation. A record index is absent where the
/// scope stores a null reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignMeshOperation {
    /// The prefix word of a flagged scope.
    pub(crate) prefix_word: Option<u32>,
    /// GUID record of the mesh that the operation takes.
    pub(crate) input_geometry: Option<u32>,
    /// GUID record of the mesh that the operation makes.
    pub(crate) output_geometry: Option<u32>,
    pub(crate) settings: DesignMeshSettings,
    /// The constant fields that store another value, by name.
    pub(crate) deviations: Vec<(String, u32)>,
}

/// The settings of a mesh operation: owner records of its parameters, and its
/// selectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignMeshSettings {
    Reduce {
        tolerance_owner: Option<u32>,
        distribution: u32,
        proportion_owner: Option<u32>,
        target: u32,
        face_count_owner: Option<u32>,
    },
    Smooth {
        smoothness_owner: Option<u32>,
    },
    ReverseNormals,
    Remove,
}

impl DesignMeshSettings {
    /// The kind of the scope that stores these settings.
    pub(crate) fn scope_kind(self) -> &'static str {
        match self {
            Self::Reduce { .. } => "MeshReduce",
            Self::Smooth { .. } => "MeshSmooth",
            Self::ReverseNormals => "MeshReverseNormals",
            Self::Remove => "MeshRemove",
        }
    }
}

rewrite_native_scalar!(DesignMeshOperation);
