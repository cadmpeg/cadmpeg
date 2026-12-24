// SPDX-License-Identifier: Apache-2.0
//! The stored settings and geometry states of a mesh operation.

use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

/// The kind of a scope that cuts mesh bodies with a plane.
pub(crate) const PLANE_CUT_KIND: &str = "MeshPlaneCut";

/// The scope fields of one mesh operation. A record index is absent where the
/// scope stores a null reference.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum DesignMeshSettings {
    /// The first source group of the scope holds the targets, and each later
    /// one holds tools.
    Combine {
        operation: u32,
        /// The algorithm selector, which a version-1 scope does not store.
        algorithm: Option<u32>,
        keep_tools: u8,
    },
    PlaneCut {
        cut: u32,
        matrix: [FiniteReal; 16],
        fill: u32,
        side: u8,
        /// Construction group that selects the cutting plane.
        plane_group: Option<u32>,
        /// Mesh operation group of the second body that a split makes.
        output_group: Option<u32>,
    },
    Reduce {
        tolerance_owner: Option<u32>,
        distribution: u32,
        proportion_owner: Option<u32>,
        target: u32,
        face_count_owner: Option<u32>,
    },
    Repair {
        density_owner: Option<u32>,
        offset_owner: Option<u32>,
        rebuild_mode: u32,
        method: u32,
    },
    Remesh {
        density_owner: Option<u32>,
        preserve_sharp_edges: bool,
        distribution: u32,
        shape_preservation_owner: Option<u32>,
        preserve_boundaries: bool,
        edge_length_owner: Option<u32>,
        target: u32,
    },
    Smooth {
        smoothness_owner: Option<u32>,
    },
    Shell {
        thickness_owner: Option<u32>,
    },
    ReverseNormals,
    Remove,
    Separate {
        multiple_bodies: u8,
        keep_body: u8,
        separation: u32,
    },
    Convert {
        method: u32,
    },
}

impl DesignMeshSettings {
    /// The kind of the scope that stores these settings.
    pub(crate) fn scope_kind(self) -> &'static str {
        match self {
            Self::Combine { .. } => "MeshCombine",
            Self::PlaneCut { .. } => PLANE_CUT_KIND,
            Self::Reduce { .. } => "MeshReduce",
            Self::Repair { .. } => "MeshRepair",
            Self::Remesh { .. } => "MeshRemesh",
            Self::Smooth { .. } => "MeshSmooth",
            Self::Shell { .. } => "MeshShell",
            Self::Separate { .. } => "MeshSeparate",
            Self::Convert { .. } => "Convert Mesh",
            Self::ReverseNormals => "MeshReverseNormals",
            Self::Remove => "MeshRemove",
        }
    }
}

rewrite_native_scalar!(DesignMeshOperation);
