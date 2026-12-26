// SPDX-License-Identifier: Apache-2.0
//! Vertex uses in loops for an IGES version that writes faces as trimmed
//! surfaces. Only the Loop (Type 508) states a vertex use, and a Trimmed
//! Surface (Type 144) names no loop entity.

use super::degrade::Unwritten;
use super::unjoined::restates_bodies;
use crate::loss::IgesLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, LoopId, PcurveId, PointId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, ShellMember};
use cadmpeg_ir::CadIr;
use std::collections::{BTreeMap, BTreeSet};

/// The document without the vertex uses of its loops, where `version` holds
/// its faces as trimmed surfaces only, and a `writer.vertex-loop-omitted` note
/// per face. A vertex use is one point of the surface, so the face keeps its
/// extent: the coedge rings bound it, or it covers a whole sphere or torus.
/// `None` when no loop uses a vertex or `version` states the loops.
///
/// # Errors
///
/// Names each face that only vertex loops bound on another support, because
/// such a face has no trimmed-surface form.
pub(super) fn without_vertex_uses(
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Option<(CadIr, Vec<LossNote>)>, Unwritten> {
    let geometry = &ir.geometry;
    if !geometry
        .loops
        .iter()
        .any(|loop_| loop_.vertices().next().is_some())
        || !restates_bodies(ir, version)
    {
        return Ok(None);
    }
    let mut loops = BTreeMap::<&LoopId, &Loop>::new();
    for loop_ in &geometry.loops {
        loops.entry(&loop_.id).or_insert(loop_);
    }
    let closed_supports = geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                surface.geometry,
                SurfaceGeometry::Solved(
                    SolvedSurfaceGeometry::Sphere(_) | SolvedSurfaceGeometry::Torus(_)
                )
            )
        })
        .map(|surface| &surface.id)
        .collect::<BTreeSet<_>>();
    let mut unbounded = BTreeSet::new();
    let mut losses = Vec::new();
    for face in &geometry.faces {
        let stated = face
            .loops
            .stated()
            .filter_map(|loop_id| loops.get(loop_id).copied())
            .collect::<Vec<_>>();
        let vertices = stated
            .iter()
            .flat_map(|loop_| loop_.vertices())
            .map(VertexId::as_str)
            .collect::<BTreeSet<_>>();
        if vertices.is_empty() {
            continue;
        }
        if stated.iter().all(|loop_| loop_.coedges().is_empty())
            && !closed_supports.contains(&face.surface)
        {
            unbounded.insert(face.id.as_str().to_owned());
            continue;
        }
        losses.push(IgesLossCode::WriterVertexLoopOmitted.note(format!(
            "IGES {} writes face {} as a trimmed surface, which states no use of vertices {}: \
             the face keeps its extent, and vertex records used nowhere else are not written",
            version.name(),
            face.id,
            vertices.into_iter().collect::<Vec<_>>().join(", ")
        )));
    }
    if !unbounded.is_empty() {
        return Err(Unwritten::of(
            CodecError::NotImplemented(format!(
                "IGES {} has no trimmed surface for a face that only a vertex loop bounds, \
                 except on a sphere or a torus",
                version.name()
            )),
            unbounded,
        ));
    }
    Ok(Some((without_uses(ir), losses)))
}

/// `ir` without its vertex loops, the vertex uses of its coedge rings, and
/// the vertices, points and parameter curves that only those uses reference.
/// The parameter curves of a vertex use in a ring run along the pole from one
/// coedge to the next, so they follow those of the coedge before the vertex.
fn without_uses(ir: &CadIr) -> CadIr {
    let mut smaller = ir.clone();
    let geometry = &mut smaller.geometry;
    let mut vertices = BTreeSet::<VertexId>::new();
    let mut pcurves = BTreeSet::<PcurveId>::new();
    let mut vertex_loops = BTreeSet::<LoopId>::new();
    let mut pole_uses = BTreeMap::<CoedgeId, Vec<PcurveUse>>::new();
    for loop_ in &mut geometry.loops {
        vertices.extend(loop_.vertices().cloned());
        pcurves.extend(loop_.vertex_pcurves().map(|use_| use_.pcurve.clone()));
        match &mut loop_.boundary {
            LoopBoundary::Vertex { .. } => {
                vertex_loops.insert(loop_.id.clone());
            }
            LoopBoundary::Ring(ring) => {
                for use_ in ring.vertex_uses() {
                    pole_uses
                        .entry(use_.after.clone())
                        .or_default()
                        .extend(use_.pcurves.iter().cloned());
                }
                if let Ok(replaced) = LoopRing::new(ring.coedges().to_vec(), Vec::new()) {
                    *ring = replaced;
                }
            }
        }
    }
    for coedge in &mut geometry.coedges {
        if coedge.pcurves.is_empty() {
            continue;
        }
        if let Some(uses) = pole_uses.remove(&coedge.id) {
            coedge.pcurves.extend(uses);
        }
    }
    geometry
        .loops
        .retain(|loop_| !vertex_loops.contains(&loop_.id));
    for face in &mut geometry.faces {
        if face
            .loops
            .stated()
            .any(|loop_id| vertex_loops.contains(loop_id))
        {
            face.loops = remaining_loops(&face.loops, &vertex_loops);
        }
    }
    for vertex in geometry
        .edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
    {
        vertices.remove(vertex);
    }
    for member in geometry.shells.iter().flat_map(|shell| &shell.members) {
        if let ShellMember::FreeVertex { id } = member {
            vertices.remove(id);
        }
    }
    for use_ in geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter())
    {
        pcurves.remove(&use_.pcurve);
    }
    let mut points = geometry
        .vertices
        .iter()
        .filter(|vertex| vertices.contains(&vertex.id))
        .map(|vertex| vertex.point.clone())
        .collect::<BTreeSet<PointId>>();
    geometry
        .vertices
        .retain(|vertex| !vertices.contains(&vertex.id));
    for vertex in &geometry.vertices {
        points.remove(&vertex.point);
    }
    geometry.points.retain(|point| !points.contains(&point.id));
    geometry
        .pcurves
        .retain(|pcurve| !pcurves.contains(&pcurve.id));
    smaller
}

/// `loops` without the loops in `removed`. A face whose outer loop is removed
/// keeps its classification only where one loop remains, which is its outer
/// loop.
fn remaining_loops(loops: &FaceLoops, removed: &BTreeSet<LoopId>) -> FaceLoops {
    let kept = |ids: &[LoopId]| {
        ids.iter()
            .filter(|loop_id| !removed.contains(*loop_id))
            .cloned()
            .collect::<Vec<_>>()
    };
    match loops {
        FaceLoops::Unspecified { loops } => FaceLoops::unspecified(kept(loops)),
        FaceLoops::Classified { outer, inner } => {
            let mut inner = kept(inner);
            if !removed.contains(outer) {
                FaceLoops::classified(outer.clone(), inner)
            } else if inner.len() == 1 {
                FaceLoops::classified(inner.remove(0), Vec::new())
            } else {
                FaceLoops::unspecified(inner)
            }
        }
        FaceLoops::PartialUnspecified { loops } => {
            FaceLoops::PartialUnspecified { loops: kept(loops) }
        }
        FaceLoops::PartialClassified { outer, inner } => FaceLoops::PartialClassified {
            outer: outer.clone().filter(|loop_id| !removed.contains(loop_id)),
            inner: kept(inner),
        },
    }
}

#[cfg(test)]
mod tests;
