// SPDX-License-Identifier: Apache-2.0
//! The triangle mesh of a `Mesh` scope (f3d.md §3.1).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::meta::{metadata_for_bulk_stream, scan_design_primary_frames, PrimaryRecords};
use super::scopes::shared_frames::marked_record_reference;
use crate::container::ContainerScan;
use crate::layout::{
    inline_mesh_record as record, inline_mesh_scope as scope, inline_mesh_topology as topology,
};
use crate::loss::named_records::NamedRecords;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{bounded_len, u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::inline_mesh::DesignInlineMesh;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;

const MESH_SCOPE_TYPE_GUID: &str = "6050B41C-C7D0-49DF-B5B9-DEC19A6682D2";
const MESH_SCOPE_TYPE_VERSION: u32 = 1;
const MESH_RECORD_TYPE_GUID: &str = "A8D4060F-FDFA-4149-B877-5D651339221E";
const MESH_RECORD_TYPE_VERSION: u32 = 9;
use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;
const COORDINATE_LEN: usize = 4;
const INDEX_LEN: usize = 4;
const MATRIX_ROWS: usize = 4;
const ELEMENT_LEN: usize = 8;
const PREFIX_WORD_LEN: usize = 4;

type PlacementRows = [[f64; MATRIX_ROWS]; 3];

#[derive(Debug, PartialEq)]
pub(crate) struct InlineMeshGeometry {
    pub(crate) scope_record_index: u32,
    pub(crate) vertices: Vec<FinitePoint3>,
    pub(crate) triangles: Vec<[u32; 3]>,
}

pub(crate) fn decode_inline_meshes(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    unread: &mut NamedRecords,
) -> Result<Vec<(DesignInlineMesh, InlineMeshGeometry)>, CodecError> {
    let mut out = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        let named = |entity: u64| format!("record {entity} of {}", entry.name);
        let mut stored = std::collections::HashMap::new();
        let primary = scan_design_primary_frames(scan, &entry.name, &meta)?;
        let records = PrimaryRecords::new(&primary, &meta);
        let mut frames = |type_guid, kind| {
            let typed = records.typed(type_guid, kind);
            for (entity, _) in typed.refused {
                unread.push(&named(entity));
            }
            typed.frames
        };
        let scopes = frames(MESH_SCOPE_TYPE_GUID, "mesh scope");
        let meshes = frames(MESH_RECORD_TYPE_GUID, "inline mesh");
        for frame in scopes {
            if frame.design_type.version != MESH_SCOPE_TYPE_VERSION {
                unread.push(&named(frame.entity_id));
                continue;
            }
            if let Some(mesh) = bytes
                .get(frame.start..frame.end)
                .and_then(scope_mesh_record)
            {
                stored.insert(frame.entity_id, mesh);
            }
        }
        for frame in meshes {
            if frame.design_type.version != MESH_RECORD_TYPE_VERSION {
                unread.push(&named(frame.entity_id));
                continue;
            }
            let (Some(window), Ok(record_index)) = (
                bytes.get(frame.start..frame.end),
                u32::try_from(frame.entity_id),
            ) else {
                unread.push(&named(frame.entity_id));
                continue;
            };
            let Some(geometry) = mesh(window) else {
                unread.push(&named(frame.entity_id));
                continue;
            };
            if stored.get(&u64::from(geometry.scope_record_index)) != Some(&record_index) {
                continue;
            }
            ctx.retain_bytes(u64_from_index(window.len()), "retain an F3D inline mesh")?;
            let byte_offset = u64_from_index(frame.start);
            let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
            out.push((
                DesignInlineMesh {
                    id: format!("{stream}:design-inline-mesh#{byte_offset}"),
                    scope_record_index: geometry.scope_record_index,
                    record_index,
                    byte_offset,
                    tessellation_id: format!("{stream}:inline-mesh#{byte_offset}"),
                },
                geometry,
            ));
        }
    }
    Ok(out)
}

fn scope_mesh_record(bytes: &[u8]) -> Option<u32> {
    let shift = match bytes.get(scope::PREFIX_FLAG)? {
        0 => 0,
        1 => PREFIX_WORD_LEN,
        _ => return None,
    };
    (View::u32_le_at(bytes, scope::MESH_COUNT.checked_add(shift)?)? == 1)
        .then(|| marked_record_reference(bytes, scope::MESH_REFERENCE.checked_add(shift)?))?
}

fn mesh(bytes: &[u8]) -> Option<InlineMeshGeometry> {
    let scope_record_index = marked_record_reference(bytes, record::SCOPE_REFERENCE)?;
    let (placement, shift) = placement(bytes)?;
    let coordinates = View::u32_le_at(bytes, record::COORDINATE_COUNT.checked_add(shift)?)?;
    let (positions, mut cursor) = lane(
        bytes,
        record::LEN.checked_add(shift)?,
        coordinates,
        COORDINATE_LEN,
    )?;
    let mut vertices = Vec::new();
    let vertex_stride = 3_usize.checked_mul(COORDINATE_LEN)?;
    for at in positions.step_by(vertex_stride) {
        let coordinate = |axis: usize| {
            let offset = axis.checked_mul(COORDINATE_LEN)?;
            View::f32_le_at(bytes, at.checked_add(offset)?).map(f64::from)
        };
        let stored = [coordinate(0)?, coordinate(1)?, coordinate(2)?];
        let [x, y, z] = placement.map_or(stored, |rows| {
            rows.map(|[a, b, c, d]| a * stored[0] + b * stored[1] + c * stored[2] + d)
        });
        vertices.push(FinitePoint3::new(Point3::new(
            x * MM_PER_CM,
            y * MM_PER_CM,
            z * MM_PER_CM,
        ))?);
    }

    let word = |offset: usize| View::u32_le_at(bytes, cursor.checked_add(offset)?);
    let corners = word(topology::CORNER_COUNT)?;
    let triangle_count = word(topology::TRIANGLE_COUNT)?;
    if word(topology::COORDINATE_COUNT_COPY)? != coordinates
        || word(topology::CORNER_COUNT_COPY)? != corners
        || triangle_count.checked_mul(3)? != corners
    {
        return None;
    }
    cursor = cursor.checked_add(topology::LEN)?;
    let (indices, edges_at) = lane(bytes, cursor, corners, INDEX_LEN)?;
    let vertex = |at: usize| {
        View::u32_le_at(bytes, at)
            .filter(|index| usize::try_from(*index).is_ok_and(|index| index < vertices.len()))
    };
    let mut triangles = Vec::new();
    let triangle_stride = 3_usize.checked_mul(INDEX_LEN)?;
    let two_indices = 2_usize.checked_mul(INDEX_LEN)?;
    for at in indices.step_by(triangle_stride) {
        triangles.push([
            vertex(at)?,
            vertex(at.checked_add(INDEX_LEN)?)?,
            vertex(at.checked_add(two_indices)?)?,
        ]);
    }

    let edge_ends = View::u32_le_at(bytes, edges_at)?;
    if !edge_ends.is_multiple_of(2) {
        return None;
    }
    let first = edges_at.checked_add(INDEX_LEN)?;
    let len = bounded_len(
        u64::from(edge_ends),
        INDEX_LEN,
        bytes.len().checked_sub(first)?,
    )?;
    let edge_bytes = len.checked_mul(INDEX_LEN)?;
    let mut edges = Vec::new();
    for at in (first..first.checked_add(edge_bytes)?).step_by(two_indices) {
        edges.push([vertex(at)?, vertex(at.checked_add(INDEX_LEN)?)?]);
    }
    let undirected = |[from, to]: [u32; 2]| [from.min(to), from.max(to)];
    let stored = edges
        .iter()
        .copied()
        .map(undirected)
        .collect::<std::collections::HashSet<_>>();
    let used = triangles
        .iter()
        .flat_map(|[a, b, c]| [[*a, *b], [*b, *c], [*c, *a]])
        .map(undirected)
        .collect::<std::collections::HashSet<_>>();
    (stored == used && stored.len() == edges.len()).then_some(InlineMeshGeometry {
        scope_record_index,
        vertices,
        triangles,
    })
}

/// The rows that place the vertices in the design, `None` for the identity,
/// and the bytes that they take before the fields that follow.
fn placement(bytes: &[u8]) -> Option<(Option<PlacementRows>, usize)> {
    match bytes.get(record::PLACEMENT_IS_IDENTITY)? {
        1 => Some((None, 0)),
        0 => {
            let mut rows = [[0.0; MATRIX_ROWS]; MATRIX_ROWS];
            for (index, element) in rows.iter_mut().flatten().enumerate() {
                let at = record::PLACEMENT_IS_IDENTITY
                    .checked_add(1)?
                    .checked_add(index.checked_mul(ELEMENT_LEN)?)?;
                *element = View::f64_le_at(bytes, at)?;
            }
            let [x, y, z, last] = rows;
            if last == [0.0, 0.0, 0.0, 1.0] {
                let matrix_bytes = MATRIX_ROWS
                    .checked_mul(MATRIX_ROWS)?
                    .checked_mul(ELEMENT_LEN)?;
                Some((Some([x, y, z]), matrix_bytes))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn lane(
    bytes: &[u8],
    start: usize,
    count: u32,
    size: usize,
) -> Option<(std::ops::Range<usize>, usize)> {
    if count == 0 || !count.is_multiple_of(3) {
        return None;
    }
    let count = bounded_len(u64::from(count), size, bytes.len().checked_sub(start)?)?;
    let end = start.checked_add(count.checked_mul(size)?)?;
    Some((start..end, end))
}

#[cfg(test)]
mod tests;
