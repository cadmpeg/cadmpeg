// SPDX-License-Identifier: Apache-2.0
//! The forms that XT gives an edge.
//!
//! `parasolid.md` §5.1: a pole of a surface is a VERTEX of the LOOP and no
//! EDGE. An EDGE without a tolerance states its curve itself, and only the FINs
//! of an EDGE with a tolerance state curves on their surfaces.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId, PcurveId, VertexId};
use cadmpeg_ir::topology::{AnchoredVertexUse, Edge, EdgeCarrier, LoopBoundary, LoopRing};

use crate::xt::encode::construction::{CarrierId, NamedCarriers};

/// The edges on a degenerate curve that start and end at one vertex.
fn point_edges(ir: &CadIr) -> BTreeMap<EdgeId, VertexId> {
    let degenerate: BTreeSet<&CurveId> = ir
        .geometry
        .curves
        .iter()
        .filter(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
            )
        })
        .map(|curve| &curve.id)
        .collect();
    ir.geometry
        .edges
        .iter()
        .filter(|edge| edge.curve().is_some_and(|curve| degenerate.contains(curve)))
        .filter_map(|edge| {
            let ends = edge.ends.as_ref()?;
            (ends.start == ends.end).then(|| (edge.id.clone(), ends.start.clone()))
        })
        .collect()
}

/// The boundary of a loop without the coedges in `points`, or `None` where the
/// loop has none of them.
fn without_points(ring: &LoopRing, points: &BTreeMap<CoedgeId, VertexId>) -> Option<LoopBoundary> {
    let kept: Vec<CoedgeId> = ring
        .coedges()
        .iter()
        .filter(|coedge| !points.contains_key(coedge))
        .cloned()
        .collect();
    if kept.len() == ring.coedges().len() {
        return None;
    }
    let Some(last) = kept.last() else {
        let vertex = ring
            .coedges()
            .iter()
            .find_map(|coedge| points.get(coedge))?;
        return Some(LoopBoundary::Vertex {
            vertex: vertex.clone(),
            pcurves: Vec::new(),
        });
    };
    let mut before = BTreeMap::new();
    let mut previous = last;
    for coedge in ring.coedges() {
        if !points.contains_key(coedge) {
            previous = coedge;
        }
        before.insert(coedge, previous);
    }
    let vertex_uses = ring
        .vertex_uses()
        .iter()
        .map(|use_| AnchoredVertexUse {
            after: before
                .get(&use_.after)
                .map_or_else(|| use_.after.clone(), |after| (*after).clone()),
            ..use_.clone()
        })
        .collect();
    LoopRing::new(kept, vertex_uses)
        .ok()
        .map(LoopBoundary::Ring)
}

/// States each edge that is one point as the vertex alone, and names the edges.
pub(super) fn without_point_edges(ir: Cow<'_, CadIr>) -> (Cow<'_, CadIr>, Vec<String>) {
    let edges = point_edges(&ir);
    let points: BTreeMap<CoedgeId, VertexId> = ir
        .geometry
        .coedges
        .iter()
        .filter_map(|coedge| Some((coedge.id.clone(), edges.get(&coedge.edge)?.clone())))
        .collect();
    if points.is_empty() {
        return (ir, Vec::new());
    }
    let mut owned = ir.into_owned();
    let mut restated = BTreeSet::new();
    for loop_ in &mut owned.geometry.loops {
        let LoopBoundary::Ring(ring) = &loop_.boundary else {
            continue;
        };
        if let Some(boundary) = without_points(ring, &points) {
            restated.extend(
                ring.coedges()
                    .iter()
                    .filter(|coedge| points.contains_key(coedge))
                    .cloned(),
            );
            loop_.boundary = boundary;
        }
    }
    let geometry = &mut owned.geometry;
    let pcurves: BTreeSet<PcurveId> = geometry
        .coedges
        .iter()
        .filter(|coedge| restated.contains(&coedge.id))
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .collect();
    geometry
        .coedges
        .retain(|coedge| !restated.contains(&coedge.id));
    let used: BTreeSet<EdgeId> = geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.clone())
        .collect();
    let removed: BTreeSet<EdgeId> = edges
        .into_keys()
        .filter(|edge| !used.contains(edge))
        .collect();
    let curves: BTreeSet<CurveId> = geometry
        .edges
        .iter()
        .filter(|edge| removed.contains(&edge.id))
        .filter_map(|edge| edge.curve().cloned())
        .collect();
    geometry.edges.retain(|edge| !removed.contains(&edge.id));
    drop_unused_curves(&mut owned, curves);
    drop_unused_pcurves(&mut owned, &pcurves);
    let names = removed.iter().map(ToString::to_string).collect();
    (Cow::Owned(owned), names)
}

/// Removes the curves in `candidates` that nothing uses.
fn drop_unused_curves(ir: &mut CadIr, mut candidates: BTreeSet<CurveId>) {
    let geometry = &ir.geometry;
    let mut used: BTreeSet<CarrierId<'_>> = geometry
        .surfaces
        .iter()
        .map(|surface| CarrierId::Surface(&surface.id))
        .chain(
            geometry
                .edges
                .iter()
                .filter_map(Edge::curve)
                .chain(
                    geometry
                        .coedges
                        .iter()
                        .filter_map(|coedge| Some(&coedge.use_curve.as_ref()?.curve)),
                )
                .map(CarrierId::Curve),
        )
        .collect();
    NamedCarriers::new(geometry).extend(&mut used);
    candidates.retain(|curve| !used.contains(&CarrierId::Curve(curve)));
    ir.geometry
        .curves
        .retain(|curve| !candidates.contains(&curve.id));
}

/// The coedges with a parameter-space curve on an edge that states a 3D curve
/// and no tolerance.
#[must_use]
pub fn exact_edge_pcurve_uses(ir: &CadIr) -> BTreeSet<&CoedgeId> {
    let exact: BTreeSet<&EdgeId> = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| {
            edge.tolerance.is_none()
                && matches!(
                    edge.carrier,
                    EdgeCarrier::Curve(_) | EdgeCarrier::Bounded(_, _)
                )
        })
        .map(|edge| &edge.id)
        .collect();
    ir.geometry
        .coedges
        .iter()
        .filter(|coedge| !coedge.pcurves.is_empty() && exact.contains(&coedge.edge))
        .map(|coedge| &coedge.id)
        .collect()
}

/// Removes the pcurves among `candidates` that nothing uses.
fn drop_unused_pcurves(ir: &mut CadIr, candidates: &BTreeSet<PcurveId>) {
    let geometry = &mut ir.geometry;
    let mut used: BTreeSet<PcurveId> = geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .collect();
    for loop_ in &geometry.loops {
        match &loop_.boundary {
            LoopBoundary::Vertex { pcurves, .. } => {
                used.extend(pcurves.iter().map(|use_| use_.pcurve.clone()));
            }
            LoopBoundary::Ring(ring) => used.extend(
                ring.vertex_uses()
                    .iter()
                    .flat_map(|use_| use_.pcurves.iter().map(|use_| use_.pcurve.clone())),
            ),
        }
    }
    geometry
        .pcurves
        .retain(|pcurve| used.contains(&pcurve.id) || !candidates.contains(&pcurve.id));
}

#[cfg(test)]
mod tests;
