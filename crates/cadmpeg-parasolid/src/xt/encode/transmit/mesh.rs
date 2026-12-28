// SPDX-License-Identifier: Apache-2.0
//! MESH surface records of the transmit writer.
//!
//! A polygonal surface becomes one type-201 MESH record that names an embedded
//! type-189 `PSM_MESH`. The PSM mesh names a `VECTOR_COMB` of positions in
//! metres and an `INTEGER_COMB` of one-based triangle position indices. Each comb holds
//! its values in teeth of `2^COMB_SHIFT` entries. The MESH record states an
//! identity placement and the position bounds. A surface that a tessellation
//! shades with one normal per vertex also states those normals: a
//! `VECTOR_COMB` normal pool parallel to the positions and an `INTEGER_COMB`
//! of normal indices equal to the position indices. The mesh types are absent
//! from base 13006, so the stream declares them at their first use.

use cadmpeg_ir::index::records::TopologyRecords;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh};

use super::super::EmitterProfile;
use super::{kind, metres, node, node_with_count, Sink, Sources};

const COMB_SHIFT: u32 = 10;
const COMB_ENCODING: u8 = 1;
const DOUBLE_PRECISION: u8 = 1;
const NO_NORMALS: u8 = 1;
const VERTEX_NORMALS: u8 = 2;
const INDEX_BITS: u32 = 32;
const POSITION_COMPONENTS: usize = 3;

#[derive(Clone)]
pub(super) struct MeshPlan {
    psm: u32,
    positions: CombPlan,
    indices: CombPlan,
    normals: Option<NormalPlan>,
}

#[derive(Clone)]
struct CombPlan {
    comb: u32,
    teeth: Vec<u32>,
}

#[derive(Clone)]
struct NormalPlan {
    values: Vec<[f64; 3]>,
    pool: CombPlan,
    indices: CombPlan,
}

fn tooth_len() -> usize {
    1 << COMB_SHIFT
}

fn tooth_count(count: usize) -> usize {
    count.div_ceil(tooth_len())
}

fn comb_plan(sources: &mut Sources<'_>, count: usize) -> Result<CombPlan, CodecError> {
    let comb = sources.take()?;
    let teeth = (0..tooth_count(count))
        .map(|_| sources.take())
        .collect::<Result<Vec<_>, _>>()?;
    Ok(CombPlan { comb, teeth })
}

pub(super) fn stated(ir: &CadIr) -> BTreeMap<&TessellationId, &SurfaceId> {
    let records = TopologyRecords::new(&ir.geometry);
    let polygonal: BTreeMap<&SurfaceId, &PolygonalSurface> = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| match &surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(polygonal)) => {
                Some((&surface.id, polygonal))
            }
            _ => None,
        })
        .collect();
    let mut covered = BTreeSet::new();
    let mut stated = BTreeMap::new();
    for tessellation in &ir.model.tessellations {
        let faces = match &tessellation.of {
            cadmpeg_ir::tessellation::Meshed::Body { faces, .. } => faces.as_slice(),
            _ => &[],
        };
        let mut supports = faces
            .iter()
            .map(|face| records.faces(face.as_str()).map(|face| &face.surface));
        let Some(Some(surface)) = supports.next() else {
            continue;
        };
        if covered.contains(surface) || !supports.all(|other| other == Some(surface)) {
            continue;
        }
        let Some(polygonal) = polygonal.get(surface) else {
            continue;
        };
        if matches!(
            tessellation.mesh(),
            TessellationMesh::CornerShadedList { .. }
        ) || tessellation.vertices() != polygonal.vertices()
            || tessellation.triangles() != polygonal.triangles()
        {
            continue;
        }
        covered.insert(surface);
        stated.insert(&tessellation.id, surface);
    }
    stated
}

pub(super) fn shading(ir: &CadIr) -> BTreeMap<SurfaceId, Vec<[f64; 3]>> {
    let tessellations: BTreeMap<&TessellationId, &Tessellation> = ir
        .model
        .tessellations
        .iter()
        .map(|tessellation| (&tessellation.id, tessellation))
        .collect();
    stated(ir)
        .into_iter()
        .filter_map(|(tessellation, surface)| {
            let normals = tessellations.get(tessellation)?.vertex_normals();
            (!normals.is_empty()).then(|| {
                let normals = normals
                    .iter()
                    .map(|normal| {
                        let normal = normal.get();
                        [normal.x, normal.y, normal.z]
                    })
                    .collect();
                (surface.clone(), normals)
            })
        })
        .collect()
}

pub(super) fn plan(
    sources: &mut Sources<'_>,
    surface: &SurfaceId,
    polygonal: &PolygonalSurface,
) -> Result<MeshPlan, CodecError> {
    let psm = sources.take()?;
    let index_count = polygonal
        .triangles()
        .len()
        .checked_mul(3)
        .ok_or_else(|| CodecError::malformed("XT mesh index count overflows"))?;
    let positions = comb_plan(sources, polygonal.vertices().len())?;
    let indices = comb_plan(sources, index_count)?;
    let normals = match sources.mesh_normals.remove(surface) {
        Some(values) => Some(NormalPlan {
            pool: comb_plan(sources, values.len())?,
            indices: comb_plan(sources, index_count)?,
            values,
        }),
        None => None,
    };
    Ok(MeshPlan {
        psm,
        positions,
        indices,
        normals,
    })
}

pub(super) fn write(
    out: &mut Sink,
    profile: &EmitterProfile<'_>,
    xmt: u32,
    owner: super::Attachment,
    polygonal: &PolygonalSurface,
    plan: &MeshPlan,
) -> Result<(), CodecError> {
    let positions = polygonal
        .vertices()
        .iter()
        .flat_map(|vertex| {
            let point = vertex.get();
            [point.x, point.y, point.z].map(|value| metres(value, profile))
        })
        .collect::<Vec<_>>();
    let mut indices = Vec::new();
    for triangle in polygonal.triangles() {
        for index in triangle {
            indices.push(
                index
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("XT mesh position index overflows"))?,
            );
        }
    }
    let mut bounds = [
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ];
    for position in positions.chunks_exact(POSITION_COMPONENTS) {
        for (axis, value) in position.iter().enumerate() {
            bounds[2 * axis] = bounds[2 * axis].min(*value);
            bounds[2 * axis + 1] = bounds[2 * axis + 1].max(*value);
        }
    }
    node(out, kind::MESH, xmt, |f| {
        f.u32(xmt);
        f.ptr(1)?;
        f.carrier(owner)?;
        f.byte(b'+');
        for bound in &bounds {
            f.real(*bound);
        }
        f.ptr(1)?;
        f.ptr(1)?;
        f.u32(0);
        f.ptr(plan.psm)?;
        f.ptr(1)
    })?;
    node_with_count(out, kind::PSM_MESH, Some(0), plan.psm, |f| {
        f.byte(DOUBLE_PRECISION);
        f.ptr(xmt)?;
        f.ptr(plan.positions.comb)?;
        f.ptr(plan.normals.as_ref().map_or(1, |normals| normals.pool.comb))?;
        f.ptr(plan.indices.comb)?;
        f.byte(if plan.normals.is_some() {
            VERTEX_NORMALS
        } else {
            NO_NORMALS
        });
        f.ptr(
            plan.normals
                .as_ref()
                .map_or(1, |normals| normals.indices.comb),
        )
    })?;
    write_comb(out, &plan.positions, &positions, VECTOR_COMB, |f, value| {
        f.real(value);
    })?;
    write_comb(out, &plan.indices, &indices, INTEGER_COMB, |f, value| {
        f.u32(value);
    })?;
    if let Some(normals) = &plan.normals {
        let values = normals.values.concat();
        write_comb(out, &normals.pool, &values, VECTOR_COMB, |f, value| {
            f.real(value);
        })?;
        write_comb(out, &normals.indices, &indices, INTEGER_COMB, |f, value| {
            f.u32(value);
        })?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct CombSpec {
    comb_kind: u16,
    tooth_kind: u16,
    stride: usize,
    bits_per_item: Option<u32>,
    label: &'static str,
}

const VECTOR_COMB: CombSpec = CombSpec {
    comb_kind: kind::VECTOR_COMB,
    tooth_kind: kind::VECTOR_TOOTH,
    stride: POSITION_COMPONENTS,
    bits_per_item: None,
    label: "vector",
};

const INTEGER_COMB: CombSpec = CombSpec {
    comb_kind: kind::INTEGER_COMB,
    tooth_kind: kind::INTEGER_TOOTH,
    stride: 1,
    bits_per_item: Some(INDEX_BITS),
    label: "index",
};

fn write_comb<T: Copy + Default>(
    out: &mut Sink,
    plan: &CombPlan,
    values: &[T],
    spec: CombSpec,
    mut write: impl FnMut(&mut super::Fields<'_>, T),
) -> Result<(), CodecError> {
    let count = u32::try_from(values.len() / spec.stride).map_err(|_| {
        CodecError::malformed(format!("XT mesh {} count does not fit u32", spec.label))
    })?;
    comb(out, spec.comb_kind, plan.comb, &plan.teeth, |f| {
        f.byte(COMB_ENCODING);
        f.u32(count);
        f.u32(capacity(&plan.teeth)?);
        if let Some(bits) = spec.bits_per_item {
            f.u32(bits);
        }
        f.u32(COMB_SHIFT);
        Ok(())
    })?;
    let tooth_items = tooth_len() * spec.stride;
    let length = u32::try_from(tooth_items)
        .map_err(|_| CodecError::malformed("XT mesh tooth length does not fit u32"))?;
    for (tooth, chunk) in plan.teeth.iter().zip(values.chunks(tooth_items)) {
        node_with_count(out, spec.tooth_kind, Some(length), *tooth, |f| {
            for index in 0..tooth_items {
                write(f, chunk.get(index).copied().unwrap_or_default());
            }
            Ok(())
        })?;
    }
    Ok(())
}

fn capacity(teeth: &[u32]) -> Result<u32, CodecError> {
    teeth
        .len()
        .checked_mul(tooth_len())
        .and_then(|capacity| u32::try_from(capacity).ok())
        .ok_or_else(|| CodecError::malformed("XT mesh comb capacity does not fit u32"))
}

fn comb(
    out: &mut Sink,
    kind: u16,
    xmt: u32,
    teeth: &[u32],
    scalars: impl FnOnce(&mut super::Fields<'_>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let count = u32::try_from(teeth.len())
        .map_err(|_| CodecError::malformed("XT mesh tooth count does not fit u32"))?;
    node_with_count(out, kind, Some(count), xmt, |f| {
        scalars(f)?;
        for tooth in teeth {
            f.ptr(*tooth)?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests;
