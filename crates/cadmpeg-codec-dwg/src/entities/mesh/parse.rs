// SPDX-License-Identifier: Apache-2.0
//! Bit-stream parsers for DWG face, solid, trace, polygon/polyface mesh, and `SubDMesh` entities.

use crate::bits::BitError;
use crate::entities::curves::parse::{check_count_bits, read_3dd, read_owned_vertices};
use crate::model::ObjectPayload;
use crate::record::RecordStreams;

use super::{
    Face3dEntity, PolylineMeshEntity, PolylinePfaceEntity, SolidTraceEntity, SubdMeshEntity,
    VertexMeshEntity, VertexPfaceEntity, VertexPfaceFaceEntity,
};

/// Maximum vertices, face integers, edges, or creases admitted in a single `MESH`.
// resource-cap: MAX_MESH_ELEMENTS = 2
const MAX_MESH_ELEMENTS: usize = 2_097_152;

/// Maximum subentity override records admitted on a single `MESH`.
// resource-cap: MAX_MESH_OVERRIDES = 2
const MAX_MESH_OVERRIDES: usize = 65_536;

pub(crate) fn parse_3dface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let (corners, invis_flags) = if rec.version.is_at_least_r2000() {
        let has_no_flags = rec.data.read_b()?;
        let z_is_zero = rec.data.read_b()?;
        let x1 = rec.data.read_rd()?;
        let y1 = rec.data.read_rd()?;
        let z1 = if z_is_zero { 0.0 } else { rec.data.read_rd()? };
        let c1 = [x1, y1, z1];
        let c2 = read_3dd(&mut rec.data, c1)?;
        let c3 = read_3dd(&mut rec.data, c2)?;
        let c4 = read_3dd(&mut rec.data, c3)?;
        let flags = if has_no_flags { 0 } else { rec.data.read_bs()? };
        ([c1, c2, c3, c4], flags)
    } else {
        let c1 = rec.data.read_3bd()?;
        let c2 = rec.data.read_3bd()?;
        let c3 = rec.data.read_3bd()?;
        let c4 = rec.data.read_3bd()?;
        let flags = rec.data.read_bs()?;
        ([c1, c2, c3, c4], flags)
    };
    Ok(ObjectPayload::Slice(Box::new(Face3dEntity {
        corners,
        invis_flags,
    })))
}

pub(crate) fn parse_solid(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_trace(rec, false)
}

pub(crate) fn parse_trace(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    parse_solid_trace(rec, true)
}

fn parse_solid_trace(
    rec: &mut RecordStreams<'_>,
    is_trace: bool,
) -> Result<ObjectPayload, BitError> {
    let thickness = rec.data.read_bt()?;
    let elevation = rec.data.read_bd()?;
    let c1 = rec.data.read_2rd()?;
    let c2 = rec.data.read_2rd()?;
    let c3 = rec.data.read_2rd()?;
    let c4 = rec.data.read_2rd()?;
    let extrusion = rec.data.read_be()?;
    Ok(ObjectPayload::Slice(Box::new(SolidTraceEntity {
        is_trace,
        thickness,
        elevation,
        corners_ocs: [c1, c2, c3, c4],
        extrusion,
    })))
}

pub(crate) fn parse_polyline_mesh(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_bs()?;
    let curve_type = rec.data.read_bs()?;
    let num_m = rec.data.read_bs()?;
    let num_n = rec.data.read_bs()?;
    let m_density = rec.data.read_bs()?;
    let n_density = rec.data.read_bs()?;
    let vertices = read_owned_vertices(rec)?;
    Ok(ObjectPayload::Slice(Box::new(PolylineMeshEntity {
        flags,
        curve_type,
        num_m,
        num_n,
        m_density,
        n_density,
        vertices,
    })))
}

pub(crate) fn parse_vertex_mesh(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_rc()?;
    let point = rec.data.read_3bd()?;
    Ok(ObjectPayload::Slice(Box::new(VertexMeshEntity {
        flags,
        point,
    })))
}

pub(crate) fn parse_polyline_pface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let num_verts = rec.data.read_bs()?;
    let num_faces = rec.data.read_bs()?;
    let vertices = read_owned_vertices(rec)?;
    Ok(ObjectPayload::Slice(Box::new(PolylinePfaceEntity {
        num_verts,
        num_faces,
        vertices,
    })))
}

pub(crate) fn parse_vertex_pface(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let flags = rec.data.read_rc()?;
    let point = rec.data.read_3bd()?;
    Ok(ObjectPayload::Slice(Box::new(VertexPfaceEntity {
        flags,
        point,
    })))
}

pub(crate) fn parse_vertex_pface_face(
    rec: &mut RecordStreams<'_>,
) -> Result<ObjectPayload, BitError> {
    let indices = [
        rec.data.read_bs_signed()?,
        rec.data.read_bs_signed()?,
        rec.data.read_bs_signed()?,
        rec.data.read_bs_signed()?,
    ];
    Ok(ObjectPayload::Slice(Box::new(VertexPfaceFaceEntity {
        indices,
    })))
}

pub(crate) fn parse_mesh(rec: &mut RecordStreams<'_>) -> Result<ObjectPayload, BitError> {
    let subdiv_level = rec.data.read_bs()?;
    let is_watertight = rec.data.read_b()?;
    let num_subdiv_vertex = rec.data.read_bl()?;
    let num_vertex = check_count_bits(
        rec.data.read_bl()?,
        MAX_MESH_ELEMENTS,
        6,
        rec.data.remaining(),
    )?;
    let mut vertices = Vec::with_capacity(num_vertex.min(256));
    for _ in 0..num_vertex {
        vertices.push(rec.data.read_3bd()?);
    }
    let num_faces = check_count_bits(
        rec.data.read_bl()?,
        MAX_MESH_ELEMENTS,
        2,
        rec.data.remaining(),
    )?;
    let mut faces = Vec::with_capacity(num_faces.min(256));
    for _ in 0..num_faces {
        faces.push(rec.data.read_bl()?);
    }
    let num_edges = check_count_bits(
        rec.data.read_bl()?,
        MAX_MESH_ELEMENTS,
        4,
        rec.data.remaining(),
    )?;
    let mut edges = Vec::with_capacity(num_edges.min(256));
    for _ in 0..num_edges {
        edges.push([rec.data.read_bl()?, rec.data.read_bl()?]);
    }
    let num_crease = check_count_bits(
        rec.data.read_bl()?,
        MAX_MESH_ELEMENTS,
        2,
        rec.data.remaining(),
    )?;
    let mut creases = Vec::with_capacity(num_crease.min(256));
    for _ in 0..num_crease {
        creases.push(rec.data.read_bd()?);
    }
    let num_overrides_u32 = rec.data.read_bl()?;
    let num_overrides = check_count_bits(
        num_overrides_u32,
        MAX_MESH_OVERRIDES,
        4,
        rec.data.remaining(),
    )?;
    for _ in 0..num_overrides {
        let _subent = rec.data.read_bl()?;
        let num_props = check_count_bits(rec.data.read_bl()?, 16, 2, rec.data.remaining())?;
        for _ in 0..num_props {
            match rec.data.read_bl()? {
                0 => {
                    let _color = rec.read_cmc()?;
                }
                1 => {
                    if rec.handles.remaining() >= 8 {
                        let _material = rec.read_handle()?;
                    }
                }
                2 => {
                    let _val = rec.data.read_bl()?;
                }
                3 => {
                    let _proj = rec.data.read_bs()?;
                    let _auto = rec.data.read_bs()?;
                    let _ut = rec.data.read_bs()?;
                    let _vt = rec.data.read_bs()?;
                    for _ in 0..16 {
                        let _m = rec.data.read_bd()?;
                    }
                }
                _ => return Err(BitError::InvalidCode),
            }
        }
    }
    Ok(ObjectPayload::Slice(Box::new(SubdMeshEntity {
        subdiv_level,
        is_watertight,
        num_subdiv_vertex,
        vertices,
        faces,
        edges,
        creases,
        num_subent_overrides: num_overrides_u32,
    })))
}
