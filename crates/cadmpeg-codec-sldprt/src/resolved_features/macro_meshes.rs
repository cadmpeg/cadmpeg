// SPDX-License-Identifier: Apache-2.0
//! The meshes that macro features hold (`docs/formats/sldprt.md`, "Macro-feature mesh").
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

use super::profiles::ExactProfiles;
use crate::carchive::reader::MacroMesh;
use crate::layout::{macro_mesh_face, macro_mesh_vertex};
use crate::loss::SldprtLossCode;
use crate::records::FeatureInputLane;

/// The meshes that the macro features of the active configuration hold, as geometry of the part.
/// Where one lane alone holds meshes, its meshes are those of the part.
pub(crate) fn meshes(
    ctx: &DecodeContext<'_>,
    lanes: &[FeatureInputLane],
    exact: &ExactProfiles,
    active: Option<usize>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Tessellation>, CodecError> {
    let holding = lanes.iter().filter_map(|lane| {
        let held = &exact.walks.get(&lane.id)?.macro_meshes;
        (!held.is_empty()).then_some((lane, held))
    });
    let holding = holding.collect::<Vec<_>>();
    let mut meshes = Vec::new();
    for (lane, held) in &holding {
        let current = holding.len() == 1 || lane.is_of(active);
        for mesh in *held {
            let read = if current {
                let bytes = table_bytes(mesh).ok_or_else(|| {
                    CodecError::malformed("macro-feature mesh byte size overflows u64")
                })?;
                ctx.retain_bytes(bytes, "retain a macro-feature mesh")?;
                tessellation(lane, mesh)
            } else {
                Err("it belongs to a configuration that is not the active one".to_owned())
            };
            match read {
                Ok(read) => meshes.push(read),
                Err(why) => {
                    losses.push(SldprtLossCode::GeometryMeshBodyNotTransferred.note(format!(
                        "a macro-feature mesh ({} vertices, {} triangles) in {} does not transfer: {why}",
                        mesh.vertices.1, mesh.faces.1, lane.id
                    )));
                }
            }
        }
    }
    Ok(meshes)
}

fn table_bytes(mesh: &MacroMesh) -> Option<u64> {
    let bytes = |count: u32, stride: usize| u64::from(count).checked_mul(u64_from_index(stride));
    bytes(mesh.vertices.1, macro_mesh_vertex::LEN)?
        .checked_add(bytes(mesh.faces.1, macro_mesh_face::LEN)?)
}

fn tessellation(lane: &FeatureInputLane, mesh: &MacroMesh) -> Result<Tessellation, String> {
    let payload = lane.native_payload.as_slice();
    let vertex = |record: &[u8]| {
        let value = |slot: usize| {
            let at = macro_mesh_vertex::COORDINATES.checked_add(8_usize.checked_mul(slot)?)?;
            let value = View::f64_le_at(record, at)?;
            Some(value * crate::stored::NATIVE_TO_IR)
        };
        Some(Point3::new(value(0)?, value(1)?, value(2)?))
    };
    let triangle = |record: &[u8]| {
        let index = |slot: usize| {
            let at = macro_mesh_face::VERTICES.checked_add(4_usize.checked_mul(slot)?)?;
            View::u32_le_at(record, at)
        };
        Some([index(0)?, index(1)?, index(2)?])
    };
    let vertices = records(payload, mesh.vertices, macro_mesh_vertex::LEN)
        .and_then(|records| records.map(vertex).collect::<Option<Vec<_>>>());
    let triangles = records(payload, mesh.faces, macro_mesh_face::LEN)
        .and_then(|records| records.map(triangle).collect::<Option<Vec<_>>>());
    let (vertices, triangles) = vertices
        .zip(triangles)
        .ok_or("its tables end before their last record")?;
    let id = TessellationId::mint(format!(
        "sldprt:feature-input:macro-mesh#{}:{}",
        lane.key(),
        mesh.vertices.0
    ));
    let id = id.map_err(|error| error.to_string())?;
    let list = TessellationMesh::List {
        vertices,
        triangles,
    };
    let mut read = Tessellation::new(id, list, Vec::new()).map_err(|error| error.to_string())?;
    read.of = Meshed::Definition {
        definition: crate::assembly::root_definition_id(),
        name: None,
        color: None,
        visible: None,
    };
    Ok(read)
}

/// The records of a table: `count` of them from `start`, each of `stride` bytes.
fn records(
    payload: &[u8],
    (start, count): (usize, u32),
    stride: usize,
) -> Option<std::slice::ChunksExact<'_, u8>> {
    let len = usize::try_from(count).ok()?.checked_mul(stride)?;
    let table = payload.get(start..start.checked_add(len)?)?;
    Some(table.chunks_exact(stride))
}

#[cfg(test)]
mod tests;
