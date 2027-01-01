// SPDX-License-Identifier: Apache-2.0
//! Edges without a curve at a pole of the face surface, where a side of the
//! parameter domain is one point. IGES has no edge without a model-space curve:
//! Type 508 states the pole as a use of the vertex with the same parameter
//! curves. A closed edge whose curve is not known has no curve too. Only the
//! parameter curves tell the two apart: those of a pole stay at the vertex. An
//! edge on a curve that is one point states the pole itself.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, VertexId};
use cadmpeg_ir::queries::carrier_display::{CarrierRef, LooseCarriers, UsedCarriers, WireCarriers};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Coedge, Edge, Loop, LoopBoundary, LoopRing, PcurveUse, ShellMember,
};
use cadmpeg_ir::CadIr;
use cadmpeg_lower::point_uses::uses_stay_at_point;

use super::records::{use_allowance, TopologyIndex};
use crate::loss::IgesLossCode;

fn single_vertex(edge: &Edge) -> Option<&VertexId> {
    let ends = edge.ends.as_ref()?;
    (edge.curve().is_none() && ends.start == ends.end).then_some(&ends.start)
}

fn with_vertex_uses(
    loop_: &Loop,
    poles: &BTreeMap<&CoedgeId, (&VertexId, Vec<PcurveUse>)>,
) -> Option<LoopBoundary> {
    let ring = loop_.coedges();
    let kept = ring
        .iter()
        .filter(|id| !poles.contains_key(id))
        .cloned()
        .collect::<Vec<_>>();
    if kept.len() == ring.len() {
        return None;
    }
    let Some(last) = kept.last() else {
        let uses = (ring.iter())
            .map(|id| poles.get(id))
            .collect::<Option<Vec<_>>>()?;
        let (vertex, _) = uses.first()?;
        let anchored = loop_.anchored_vertex_uses();
        if uses.iter().any(|(other, _)| other != vertex)
            || anchored.iter().any(|use_| use_.vertex != **vertex)
        {
            return None;
        }
        let mut pcurves = Vec::new();
        for (id, (_, own)) in ring.iter().zip(&uses) {
            pcurves.extend(own.iter().cloned());
            for use_ in anchored.iter().filter(|use_| use_.after == *id) {
                pcurves.extend(use_.pcurves.iter().cloned());
            }
        }
        return Some(LoopBoundary::Vertex {
            vertex: (*vertex).clone(),
            pcurves,
        });
    };
    let mut stated = loop_.anchored_vertex_uses().iter().collect::<Vec<_>>();
    let mut vertex_uses = Vec::new();
    let mut after = last;
    // The uses before the first kept coedge follow the last one, so the walk
    // starts at the first kept coedge.
    let first = ring.iter().position(|id| !poles.contains_key(id))?;
    let (head, tail) = ring.split_at(first);
    for id in tail.iter().chain(head) {
        if let Some((vertex, pcurves)) = poles.get(id) {
            vertex_uses.push(AnchoredVertexUse {
                pcurves: pcurves.clone(),
                ..AnchoredVertexUse::new((*vertex).clone(), after.clone())
            });
        } else {
            after = id;
        }
        stated.retain(|use_| {
            if use_.after != *id {
                return true;
            }
            vertex_uses.push(AnchoredVertexUse {
                after: after.clone(),
                ..(*use_).clone()
            });
            false
        });
    }
    LoopRing::new(kept, vertex_uses)
        .ok()
        .map(LoopBoundary::Ring)
}

fn traversed_uses(
    coedge: &Coedge,
    index: &TopologyIndex<'_>,
    losses: &mut Vec<LossNote>,
) -> Vec<PcurveUse> {
    let mut uses = Vec::new();
    for use_ in &coedge.pcurves {
        let mut use_ = use_.clone();
        if use_.parameter_range.is_none() {
            let range = (index.records.pcurves(use_.pcurve.as_str()))
                .and_then(|pcurve| pcurve.directed_range_of(&use_, coedge.sense));
            if range.is_none() {
                losses.push(IgesLossCode::WriterPcurveOmitted.note(format!(
                    "parameter curve {} of coedge {} was not written: the curve states no interval at the pole of its surface",
                    use_.pcurve, coedge.id
                )));
                continue;
            }
            use_.parameter_range = range;
        }
        uses.push(use_);
    }
    uses
}

fn pole_edges<'ir>(
    ctx: &DecodeContext<'_>,
    topology: &TopologyIndex<'ir>,
) -> Result<BTreeMap<&'ir EdgeId, &'ir VertexId>, ResourceLimit> {
    let geometry = &topology.ir.geometry;
    let closed = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, (edge, single_vertex(edge)?))))
        .collect::<BTreeMap<_, _>>();
    let index = &topology.model;
    let mut poles = BTreeMap::new();
    let mut others = BTreeSet::new();
    for coedge in &geometry.coedges {
        let Some(&(edge, vertex)) = closed.get(&coedge.edge) else {
            continue;
        };
        let surface = topology.records.coedge_surface(coedge);
        let stays = match (surface, index.vertex_position(vertex.as_str())) {
            (Some(surface), Some((point, _))) => uses_stay_at_point(
                EvaluationAdmission::Write(ctx),
                index,
                &surface.geometry,
                &coedge.pcurves,
                |id| topology.records.pcurves(id.as_str()),
                *point,
                use_allowance(topology, coedge, edge),
            )?,
            _ => false,
        };
        if stays {
            poles.insert(&edge.id, vertex);
        } else {
            others.insert(&edge.id);
        }
    }
    poles.retain(|edge, _| !others.contains(edge));
    Ok(poles)
}

fn wider(left: PositiveLength, right: PositiveLength) -> PositiveLength {
    if left.get() < right.get() {
        right
    } else {
        left
    }
}

pub(super) fn pole_edges_as_vertex_uses<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), ResourceLimit> {
    let geometry = &ir.geometry;
    if geometry
        .edges
        .iter()
        .all(|edge| single_vertex(edge).is_none())
    {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let index = TopologyIndex::new(ir);
    let vertices = pole_edges(ctx, &index)?;
    if vertices.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let (result, losses) = with_poles(&index, &vertices);
    Ok((Cow::Owned(result), losses))
}

/// The edges of coedges that start and end at one vertex on a curve that is one
/// point, without those that a wire shell names or that a coedge states on a
/// curve of its own.
fn point_edges(ir: &CadIr) -> BTreeMap<&EdgeId, &VertexId> {
    let geometry = &ir.geometry;
    let points = (geometry.curves.iter())
        .filter(|curve| {
            matches!(&curve.geometry, CurveGeometry::Solved(solved) if solved.single_point().is_some())
        })
        .map(|curve| &curve.id)
        .collect::<BTreeSet<_>>();
    if points.is_empty() {
        return BTreeMap::new();
    }
    let wires = (geometry.shells.iter())
        .flat_map(|shell| &shell.members)
        .filter_map(|member| match member {
            ShellMember::WireEdge { id } => Some(id),
            ShellMember::FreeVertex { .. } | ShellMember::Subd { .. } => None,
        })
        .collect::<BTreeSet<_>>();
    let used = (geometry.coedges.iter())
        .map(|coedge| &coedge.edge)
        .collect::<BTreeSet<_>>();
    let restated = (geometry.coedges.iter())
        .filter(|coedge| coedge.use_curve.is_some())
        .map(|coedge| &coedge.edge)
        .collect::<BTreeSet<_>>();
    (geometry.edges.iter())
        .filter(|edge| used.contains(&edge.id))
        .filter(|edge| !wires.contains(&edge.id) && !restated.contains(&edge.id))
        .filter(|edge| edge.curve().is_some_and(|curve| points.contains(curve)))
        .filter_map(|edge| {
            let ends = edge.ends.as_ref()?;
            (ends.start == ends.end).then_some((&edge.id, &ends.start))
        })
        .collect()
}

/// `ir` with each edge on a curve that is one point as a use of its vertex, and
/// without the point curves that nothing else names and that the source does not
/// state as geometry of their own. Such an edge bounds no area, so it does not
/// open a solid.
///
/// # Errors
///
/// Propagates the nesting refusal of the walk over the constructions.
pub(super) fn point_edges_as_vertex_uses<'ir>(
    ctx: &DecodeContext<'_>,
    ir: Cow<'ir, CadIr>,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let vertices = point_edges(&ir);
    if vertices.is_empty() {
        return Ok((ir, Vec::new()));
    }
    let (mut result, losses) = with_poles(&TopologyIndex::new(&ir), &vertices);
    let points = (ir.geometry.edges.iter())
        .filter(|edge| vertices.contains_key(&edge.id))
        .filter_map(Edge::curve)
        .collect::<BTreeSet<_>>();
    let geometry = &result.geometry;
    let used = UsedCarriers::of(geometry, WireCarriers::OfTheBody);
    let loose = LooseCarriers::of(ctx, geometry, &used)?;
    let unnamed = (geometry.curves.iter())
        .filter(|curve| points.contains(&curve.id) && loose.contains(CarrierRef::Curve(&curve.id)))
        .filter(|curve| {
            (curve.source_object.as_ref()).is_none_or(|source| source.geometry_role.is_none())
        })
        .map(|curve| curve.id.clone())
        .collect::<BTreeSet<CurveId>>();
    (result.geometry.curves).retain(|curve| !unnamed.contains(&curve.id));
    Ok((Cow::Owned(result), losses))
}

/// The document of `index` with the edges `vertices` as uses of their vertices.
fn with_poles(
    index: &TopologyIndex<'_>,
    vertices: &BTreeMap<&EdgeId, &VertexId>,
) -> (CadIr, Vec<LossNote>) {
    let ir = index.ir;
    let geometry = &ir.geometry;
    let mut losses = Vec::new();
    let mut poles = BTreeMap::new();
    for coedge in &geometry.coedges {
        if let Some(vertex) = vertices.get(&coedge.edge) {
            let uses = traversed_uses(coedge, index, &mut losses);
            poles.insert(&coedge.id, (*vertex, uses));
        }
    }
    let mut result = ir.clone();
    let mut widest = BTreeMap::new();
    for edge in &geometry.edges {
        if let Some((vertex, tolerance)) = vertices.get(&edge.id).zip(edge.tolerance) {
            let widest = widest.entry(*vertex).or_insert(tolerance);
            *widest = wider(*widest, tolerance);
        }
    }
    for vertex in &mut result.geometry.vertices {
        if let Some(edge) = widest.get(&vertex.id) {
            vertex.tolerance = Some(vertex.tolerance.map_or(*edge, |own| wider(own, *edge)));
        }
    }
    let mut stated = BTreeSet::new();
    for loop_ in &mut result.geometry.loops {
        if let Some(boundary) = with_vertex_uses(loop_, &poles) {
            stated.extend(loop_.coedges().iter().cloned());
            loop_.boundary = boundary;
            for id in loop_.coedges() {
                stated.remove(id);
            }
        }
    }
    let result_geometry = &mut result.geometry;
    result_geometry
        .coedges
        .retain(|coedge| !stated.contains(&coedge.id));
    let used = result_geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.clone())
        .collect::<BTreeSet<_>>();
    result_geometry
        .edges
        .retain(|edge| !vertices.contains_key(&edge.id) || used.contains(&edge.id));
    (result, losses)
}

#[cfg(test)]
mod tests;
