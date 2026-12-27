// SPDX-License-Identifier: Apache-2.0
//! Edges that a `Chamfer` feature bevels, from the planar faces of its transition.

use super::blend_spine::{edge_points, plane_rows, EdgeRows};
use super::fillet_blends::{
    agrees, edges_by_sole_spec, replaceable, treatment_faces, GroupBinding, TreatmentFaces,
};
use super::treatment_candidates::shared_support_edges;
use crate::design::edge_resolve::group_edges::{GroupEdges, TreatmentSet, TreatmentSize};
use cadmpeg_f3d_native::history_records::{AsmHistoricalTopology, AsmHistoricalTransition};
use cadmpeg_ir::math::{Point3, Vector3};
use std::collections::HashSet;

const CHAMFER_SETBACK_TOLERANCE: f64 = 1.0e-6;
pub(super) const CHAMFER_ALONG_TOLERANCE: f64 = 1.0e-9;
const CHAMFER_ACROSS_MINIMUM: f64 = 1.0e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Bevel {
    setbacks: [f64; 2],
    edge: i64,
}

fn setback(
    bevel: (Point3, Vector3),
    support_normal: Vector3,
    edge: (Point3, Vector3),
) -> Option<f64> {
    let (origin, normal) = bevel;
    let (point, tangent) = edge;
    let across = support_normal.cross(tangent).unit()?;
    let slope = normal.dot(across);
    if slope.abs() < CHAMFER_ACROSS_MINIMUM {
        return None;
    }
    Some((normal.dot(point.vector_from(origin)) / slope).abs())
}

fn transition_bevels(
    transition: &AsmHistoricalTransition,
    input: &AsmHistoricalTopology,
    output: &AsmHistoricalTopology,
) -> Option<Vec<Bevel>> {
    let TreatmentFaces {
        input_boundaries,
        input_carriers,
        supports,
        ..
    } = treatment_faces(transition, input, output)?;
    let output_planes = plane_rows(output);
    let input_planes = plane_rows(input);
    let edges = EdgeRows::new(input);
    let points = edge_points(input);
    let deleted = transition
        .topology
        .edges
        .deleted
        .iter()
        .copied()
        .collect::<HashSet<_, cadmpeg_ir::identity_hash::FastBuildHasher>>();
    let mut bevels = Vec::new();
    let mut replaced = HashSet::<_, cadmpeg_ir::identity_hash::FastBuildHasher>::default();
    for (_, carrier, supports, complete) in supports {
        if !complete {
            return None;
        }
        let (origin, normal) = output_planes.get(&carrier).copied().flatten()?;
        let normal = normal.unit()?;
        let mut along = Vec::new();
        for (sides, edge) in shared_support_edges(&supports, &input_boundaries) {
            let tangent = edges.geometry(edge).tangent()?;
            let tangent = tangent.unit()?;
            if normal.dot(tangent).abs() <= CHAMFER_ALONG_TOLERANCE {
                along.push((sides, edge, tangent));
            }
        }
        let [([left, right], edge, tangent)] = along.as_slice() else {
            return None;
        };
        if !deleted.contains(edge) || !replaced.insert(*edge) {
            return None;
        }
        let point = points.get(edge).copied().flatten()?;
        let support_normal = |support: &i64| {
            let carrier = input_carriers.get(support).copied().flatten()?;
            input_planes.get(&carrier).copied().flatten()?.1.unit()
        };
        let mut setbacks = [
            setback((origin, normal), support_normal(left)?, (point, *tangent))?,
            setback((origin, normal), support_normal(right)?, (point, *tangent))?,
        ];
        setbacks.sort_by(f64::total_cmp);
        bevels.push(Bevel {
            setbacks,
            edge: *edge,
        });
    }
    Some(bevels)
}

fn group_edges(specs: &[Option<[f64; 2]>], bevels: &[Bevel]) -> Option<Vec<Vec<i64>>> {
    edges_by_sole_spec(
        specs,
        bevels.iter().map(|bevel| (bevel.edge, bevel.setbacks)),
        |spec, setbacks| {
            spec.iter()
                .zip(setbacks)
                .all(|(want, have)| (want - have).abs() <= CHAMFER_SETBACK_TOLERANCE)
        },
    )
}

pub(super) fn bind_chamfer_groups(
    sets: &mut [TreatmentSet<'_>],
    previous_state_id: i64,
    states: (
        &AsmHistoricalTransition,
        &AsmHistoricalTopology,
        &AsmHistoricalTopology,
    ),
) -> GroupBinding {
    let (transition, input, output) = states;
    let Some(bevels) = transition_bevels(transition, input, output) else {
        return GroupBinding::Unbound;
    };
    let specs = sets
        .iter()
        .map(|set| match set.size {
            TreatmentSize::Setbacks(mut setbacks) => {
                setbacks.sort_by(f64::total_cmp);
                Some(setbacks)
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let Some(edges) = group_edges(&specs, &bevels) else {
        return GroupBinding::Unbound;
    };
    if !sets
        .iter()
        .zip(&edges)
        .all(|(set, slots)| agrees(&set.edges, previous_state_id, slots))
    {
        return GroupBinding::Unbound;
    }
    let mut rebound = false;
    for (set, slots) in sets.iter_mut().zip(edges) {
        let bound = GroupEdges::state(previous_state_id, slots);
        if replaceable(set).is_some() && bound != GroupEdges::Unread {
            set.edges = bound;
            rebound = true;
        }
    }
    if rebound {
        GroupBinding::Bound
    } else {
        GroupBinding::Unbound
    }
}

#[cfg(test)]
mod tests;
