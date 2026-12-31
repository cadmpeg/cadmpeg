// SPDX-License-Identifier: Apache-2.0
//! The side of a Type 140 offset whose indicator states none.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::directory::DirectoryEntry;
use crate::entities::geometry::SourceSequences;
use crate::global::ProjectedGlobal;
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::{SurfaceId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::CadIr;
use std::collections::BTreeSet;

/// Charges each offset that took a likely side, except where the vertices of
/// its Type 510 faces show that side. `brep_faces` holds those faces: their
/// vertices are Type 502 coordinates, which no surface evaluation gave.
pub(in crate::entities) fn charge_assumed(
    ir: &CadIr,
    brep_faces: &[Face],
    entries: &crate::directory::SeqIndex<&DirectoryEntry>,
    global: &ProjectedGlobal,
    sequences: &SourceSequences,
    ctx: &DecodeContext<'_>,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    if sequences.assumed_offset_sides().is_empty() {
        return Ok(losses);
    }
    let index = ModelIndex::new_model_only(ir);
    for sequence in sequences.assumed_offset_sides() {
        let surface = crate::ids::surface(&crate::ids::Stem::directory(*sequence));
        let (Some(entry), Some(ProceduralSurfaceDefinition::Offset(offset))) = (
            entries.get(*sequence),
            index
                .procedural_surface_for_surface(surface.as_str(), StandardIndex)
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition),
        ) else {
            continue;
        };
        let vertices = face_vertices(&index, brep_faces, &surface);
        if vertices_lie_on_offset(
            &index,
            &vertices,
            offset,
            global.minimum_resolution_mm(),
            ctx,
        )? {
            continue;
        }
        crate::entities::push_attributed_loss(
            &mut losses,
            entry,
            IgesLossCode::OffsetSideAssumed,
            format_args!(
                "the Type 140 offset indicator is not the unit support normal or its negation; \
                 the surface is offset to the {} side of its support",
                if offset.distance().get() < 0.0 {
                    "negative"
                } else {
                    "positive"
                }
            ),
        );
    }
    Ok(losses)
}

fn face_vertices<'a>(
    index: &ModelIndex<'a>,
    faces: &[Face],
    surface: &SurfaceId,
) -> BTreeSet<&'a VertexId> {
    let mut vertices = BTreeSet::new();
    for loop_id in faces
        .iter()
        .filter(|face| face.surface == *surface)
        .flat_map(|face| face.loops.stated())
    {
        let Some(boundary) = index.loops(loop_id.as_str(), StandardIndex) else {
            continue;
        };
        vertices.extend(boundary.vertices());
        for coedge in boundary.coedges() {
            vertices.extend(
                index
                    .coedges(coedge.as_str(), StandardIndex)
                    .and_then(|coedge| index.edges(coedge.edge.as_str(), StandardIndex))
                    .into_iter()
                    .flat_map(cadmpeg_ir::topology::Edge::vertices),
            );
        }
    }
    vertices
}

/// Whether each vertex is within `resolution` of the offset of its nearest
/// point on the NURBS support, placed or not. The other side is twice the
/// distance away from such a vertex, so a distance within the resolution shows
/// no side.
fn vertices_lie_on_offset(
    index: &ModelIndex<'_>,
    vertices: &BTreeSet<&VertexId>,
    offset: &OffsetSurfaceConstruction,
    resolution: f64,
    ctx: &DecodeContext<'_>,
) -> Result<bool, CodecError> {
    let distance = offset.distance().get();
    let support = index
        .surfaces(offset.support().as_str(), StandardIndex)
        .and_then(|surface| surface.geometry.solved());
    let Some((SolvedSurfaceGeometry::Nurbs(support), placements)) =
        support.map(SolvedSurfaceGeometry::unplaced_with_placements)
    else {
        return Ok(false);
    };
    let Ok(back) = placements
        .iter()
        .map(|placement| placement.try_inverse_affine())
        .collect::<Result<Vec<_>, _>>()
    else {
        return Ok(false);
    };
    if vertices.is_empty() || distance.abs() <= resolution {
        return Ok(false);
    }
    for vertex in vertices {
        let Some((position, _)) = index.vertex_position(vertex.as_str()) else {
            return Ok(false);
        };
        let Some(carried) = back.iter().try_fold(*position, |point, inverse| {
            inverse.apply_point(point).map(FinitePoint3::get)
        }) else {
            return Ok(false);
        };
        let Some((at, foot)) = cadmpeg_ir::eval::nurbs_surface_parameter_and_point_near_point(
            ctx, support, carried, None,
        )?
        else {
            return Ok(false);
        };
        let partials = finite_or_refusal(cadmpeg_ir::eval::nurbs_surface_partials(
            ctx, support, at.u, at.v, None,
        ))?;
        // du x dv of the placed tangents is the normal of the placed support.
        let placed = partials.and_then(|partials| {
            placements.iter().rev().try_fold(
                (foot.get(), partials.du.get(), partials.dv.get()),
                |(foot, du, dv), placement| {
                    Some((
                        placement.apply_point(foot)?.get(),
                        placement.apply_vector(du)?.get(),
                        placement.apply_vector(dv)?.get(),
                    ))
                },
            )
        });
        let Some((foot, Some(normal))) =
            placed.map(|(foot, du, dv)| (foot, super::unit_vector(du.cross(dv))))
        else {
            return Ok(false);
        };
        let image = Point3::new(
            foot.x + distance * normal.x,
            foot.y + distance * normal.y,
            foot.z + distance * normal.z,
        );
        if position.distance(image) > resolution {
            return Ok(false);
        }
    }
    Ok(true)
}
