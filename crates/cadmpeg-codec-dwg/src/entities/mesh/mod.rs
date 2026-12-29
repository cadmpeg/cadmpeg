// SPDX-License-Identifier: Apache-2.0
//! Planar face, solid, trace, polygon mesh, polyface mesh, and subdivision mesh entities.

pub(crate) mod map;
pub(crate) mod parse;

use crate::entities::curves::OwnedVertices;

/// Parsed `3DFACE` (`0x1C`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Face3dEntity {
    pub(crate) corners: [[f64; 3]; 4],
    pub(crate) invis_flags: u16,
}

/// Parsed `SOLID` (`0x1F`) or `TRACE` (`0x20`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SolidTraceEntity {
    pub(crate) is_trace: bool,
    pub(crate) thickness: f64,
    pub(crate) elevation: f64,
    pub(crate) corners_ocs: [[f64; 2]; 4],
    pub(crate) extrusion: [f64; 3],
}

/// Parsed `POLYLINE_MESH` (`0x1E`) header entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PolylineMeshEntity {
    pub(crate) flags: u16,
    pub(crate) curve_type: u16,
    pub(crate) num_m: u16,
    pub(crate) num_n: u16,
    pub(crate) m_density: u16,
    pub(crate) n_density: u16,
    pub(crate) vertices: OwnedVertices,
}

/// Parsed `VERTEX_MESH` (`0x0C`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VertexMeshEntity {
    pub(crate) flags: u8,
    pub(crate) point: [f64; 3],
}

/// Parsed `POLYLINE_PFACE` (`0x1D`) header entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PolylinePfaceEntity {
    pub(crate) num_verts: u16,
    pub(crate) num_faces: u16,
    pub(crate) vertices: OwnedVertices,
}

/// Parsed `VERTEX_PFACE` (`0x0D`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct VertexPfaceEntity {
    pub(crate) flags: u8,
    pub(crate) point: [f64; 3],
}

/// Parsed `VERTEX_PFACE_FACE` (`0x0E`) face-record entity (1-based signed indices).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VertexPfaceFaceEntity {
    pub(crate) indices: [i16; 4],
}

/// Parsed `MESH` (`AcDbSubDMesh`) subdivision mesh entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SubdMeshEntity {
    pub(crate) subdiv_level: u16,
    pub(crate) is_watertight: bool,
    pub(crate) num_subdiv_vertex: u32,
    pub(crate) vertices: Vec<[f64; 3]>,
    pub(crate) faces: Vec<u32>,
    pub(crate) edges: Vec<[u32; 2]>,
    pub(crate) creases: Vec<f64>,
    pub(crate) num_subent_overrides: u32,
}
