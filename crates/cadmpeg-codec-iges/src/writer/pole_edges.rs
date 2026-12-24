// SPDX-License-Identifier: Apache-2.0
//! Edges without a curve at one vertex. Such an edge is a pole of the face
//! surface, where a side of the parameter domain is one point. IGES has no edge
//! without a model-space curve: Type 508 states the pole as a use of the vertex
//! with the same parameter curves.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::pcurve::Pcurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::ids::{CoedgeId, EdgeId, PcurveId, VertexId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{
    AnchoredVertexUse, Coedge, Edge, Loop, LoopBoundary, LoopRing, PcurveUse, Sense,
};
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;

/// The vertex of an edge that has no curve and starts and ends there.
fn pole_vertex(edge: &Edge) -> Option<&VertexId> {
    let ends = edge.ends.as_ref()?;
    (edge.curve().is_none() && ends.start == ends.end).then_some(&ends.start)
}

/// The boundary of `loop_` with each coedge in `poles` stated as a use of its
/// vertex after the coedge that arrives there. `None` where no coedge is in
/// `poles`, or where two are and no other coedge is left to arrive.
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

/// The parameter curves of `coedge` as uses in the direction of its loop. A
/// curve that states no interval is left out and named in `losses`.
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

/// `ir` with each edge that has no curve and lies at one vertex stated as a
/// use of that vertex in each loop that uses the edge.
pub(super) fn pole_edges_as_vertex_uses(ir: &CadIr) -> (Cow<'_, CadIr>, Vec<LossNote>) {
    let geometry = &ir.geometry;
    let vertices = geometry
        .edges
        .iter()
        .filter_map(|edge| Some((&edge.id, pole_vertex(edge)?)))
        .collect::<BTreeMap<&EdgeId, _>>();
    if vertices.is_empty() {
        return (Cow::Borrowed(ir), Vec::new());
    }
    let pcurves = geometry
        .pcurves
        .iter()
        .map(|pcurve| (&pcurve.id, pcurve))
        .collect::<BTreeMap<_, _>>();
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
    (Cow::Owned(result), losses)
}
