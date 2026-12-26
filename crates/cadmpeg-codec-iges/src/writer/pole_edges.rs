// SPDX-License-Identifier: Apache-2.0
//! Edges without a curve at a pole of the face surface, where a side of the
//! parameter domain is one point. IGES has no edge without a model-space curve:
//! Type 508 states the pole as a use of the vertex with the same parameter
//! curves. A closed edge whose curve is not known has no curve too. Only the
//! parameter curves tell the two apart: those of a pole stay at the vertex.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::codec::write::point_uses::uses_stay_at_point;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::{CoedgeId, EdgeId, PcurveId, VertexId};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Coedge, Edge, Loop, LoopBoundary, LoopRing, PcurveUse, Sense,
};
use cadmpeg_ir::units::binding_allowance;
use cadmpeg_ir::CadIr;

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
        let [only] = ring else {
            return None;
        };
        let (vertex, pcurves) = poles.get(only)?;
        return Some(LoopBoundary::Vertex {
            vertex: (*vertex).clone(),
            pcurves: pcurves.clone(),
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
                vertex: (*vertex).clone(),
                after: after.clone(),
                pcurves: pcurves.clone(),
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
    pcurves: &BTreeMap<&PcurveId, &Pcurve>,
    losses: &mut Vec<LossNote>,
) -> Vec<PcurveUse> {
    let mut uses = Vec::new();
    for use_ in &coedge.pcurves {
        let mut use_ = use_.clone();
        if use_.parameter_range.is_none() {
            let range = pcurves
                .get(&use_.pcurve)
                .and_then(|pcurve| pcurve.parameter_range())
                .and_then(|range| {
                    let [start, end] = range.get();
                    DirectedParameterRange::new(match coedge.sense {
                        Sense::Forward => [start, end],
                        Sense::Reversed => [end, start],
                    })
                    .ok()
                });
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
    ir: &'ir CadIr,
    pcurves: &BTreeMap<&PcurveId, &Pcurve>,
) -> Result<BTreeMap<&'ir EdgeId, &'ir VertexId>, ResourceLimit> {
    let geometry = &ir.geometry;
    let closed = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, (edge, single_vertex(edge)?))))
        .collect::<BTreeMap<_, _>>();
    let index = ModelIndex::new_model_only(ir);
    let faces = geometry
        .faces
        .iter()
        .flat_map(|face| face.loops.stated().map(move |id| (id, face)))
        .collect::<BTreeMap<_, _>>();
    let mut poles = BTreeMap::new();
    let mut others = BTreeSet::new();
    for coedge in &geometry.coedges {
        let Some(&(edge, vertex)) = closed.get(&coedge.edge) else {
            continue;
        };
        let face = faces.get(&coedge.owner_loop).and_then(|face| {
            let surface = index.surfaces(face.surface.as_str(), StandardIndex)?;
            Some((surface, face.tolerance))
        });
        let stays = match (face, index.vertex_position(vertex.as_str())) {
            (Some((surface, tolerance)), Some((point, vertex_tolerance))) => uses_stay_at_point(
                EvaluationAdmission::Write(ctx),
                &index,
                &surface.geometry,
                &coedge.pcurves,
                |id| pcurves.get(id).copied(),
                *point,
                binding_allowance(
                    ir.tolerances.linear,
                    &[
                        tolerance.map(PositiveLength::get),
                        edge.tolerance.map(PositiveLength::get),
                        *vertex_tolerance,
                    ],
                ),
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
    let pcurves = geometry
        .pcurves
        .iter()
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect::<BTreeMap<_, _>>();
    let vertices = pole_edges(ctx, ir, &pcurves)?;
    if vertices.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }
    let mut losses = Vec::new();
    let mut poles = BTreeMap::new();
    for coedge in &geometry.coedges {
        if let Some(vertex) = vertices.get(&coedge.edge) {
            let uses = traversed_uses(coedge, &pcurves, &mut losses);
            poles.insert(&coedge.id, (*vertex, uses));
        }
    }
    let mut result = ir.clone();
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
    Ok((Cow::Owned(result), losses))
}
