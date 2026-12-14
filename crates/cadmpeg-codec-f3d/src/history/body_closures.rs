// SPDX-License-Identifier: Apache-2.0
//! Body intersection, touching, and closure walks.

use super::topology_rows::{KeyedRows, ShellRanks};
use super::{EPS_HISTORY_SAME_AXIS_LINE_E8, EPS_HISTORY_SAME_AXIS_LINE_E9};
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
    AsmHistoricalTopologyDelta,
};
#[cfg(test)]
use std::collections::BTreeSet;

pub(crate) fn stable_ref(id: &str) -> Option<i64> {
    id.rsplit_once('#')?
        .1
        .split(':')
        .next()?
        .parse::<i64>()
        .ok()
}

pub(crate) fn same_axis_line(
    left: (cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3),
    right: (cadmpeg_ir::math::Point3, cadmpeg_ir::math::Vector3),
) -> bool {
    let direction_dot = left.1.dot(right.1);
    if (direction_dot.abs() - 1.0).abs() > EPS_HISTORY_SAME_AXIS_LINE_E9 {
        return false;
    }
    let distance = right.0.vector_from(left.0).cross(left.1).norm();
    distance.is_finite() && distance <= EPS_HISTORY_SAME_AXIS_LINE_E8
}

pub(crate) fn changed_topology_family_refs(
    delta: &AsmHistoricalTopologyDelta,
    deleted: bool,
) -> Vec<i64> {
    let families = [
        &delta.bodies,
        &delta.regions,
        &delta.shells,
        &delta.faces,
        &delta.loops,
        &delta.coedges,
        &delta.edges,
        &delta.vertices,
        &delta.points,
        &delta.surfaces,
        &delta.curves,
        &delta.pcurves,
    ];
    let mut changed = Vec::new();
    for family in families {
        let members = if deleted {
            family.deleted.iter().chain([].iter())
        } else {
            family.inserted.iter().chain(family.updated.iter())
        };
        for &member in members {
            changed.push(member);
        }
    }
    changed.sort_unstable();
    changed.dedup();
    changed
}

#[cfg(test)]
pub(super) fn bodies_intersecting(
    topology: &AsmHistoricalTopology,
    changed: &BTreeSet<i64>,
) -> Option<BTreeSet<i64>> {
    bodies_touching(topology, &[&changed.iter().copied().collect::<Vec<_>>()])
        .and_then(|touched| touched.into_iter().next())
        .map(|v| v.into_iter().collect())
}

/// The bodies whose topological closure contains an entity of each query,
/// from one walk of the closures.
pub(super) fn bodies_touching(
    topology: &AsmHistoricalTopology,
    queries: &[&[i64]],
) -> Option<Vec<Vec<i64>>> {
    let mut touched = vec![Vec::new(); queries.len()];
    let mut queried = super::binding::FastMap::<i64, Vec<usize>>::default();
    for (query, entities) in queries.iter().enumerate() {
        for &entity in *entities {
            queried.entry(entity).or_default().push(query);
        }
    }
    BodyClosures::new(topology).walk(&topology.bodies, |body, entity| {
        if let Some(matches) = queried.get(&entity) {
            for &query in matches {
                if touched[query].last() != Some(&body) {
                    touched[query].push(body);
                }
            }
        }
    })?;
    for bodies in &mut touched {
        bodies.sort_unstable();
        bodies.dedup();
    }
    Some(touched)
}

/// The relations and carriers of one topology, keyed for walks of the
/// topological closures of its bodies.
pub(super) struct BodyClosures<'t> {
    body_regions: KeyedRows<'t, AsmHistoricalRelation>,
    region_shells: KeyedRows<'t, AsmHistoricalRelation>,
    shell_faces: KeyedRows<'t, AsmHistoricalRelation>,
    shell_wire_edges: KeyedRows<'t, AsmHistoricalRelation>,
    shell_free_vertices: KeyedRows<'t, AsmHistoricalRelation>,
    face_loops: KeyedRows<'t, AsmHistoricalRelation>,
    loop_coedges: KeyedRows<'t, AsmHistoricalRelation>,
    coedges: KeyedRows<'t, AsmHistoricalCoedge>,
    edges: KeyedRows<'t, AsmHistoricalEdge>,
    face_surfaces: KeyedRows<'t, AsmHistoricalCarrierBinding>,
    edge_curves: KeyedRows<'t, AsmHistoricalOptionalCarrierBinding>,
    coedge_pcurves: KeyedRows<'t, AsmHistoricalOptionalCarrierBinding>,
    vertex_points: KeyedRows<'t, AsmHistoricalCarrierBinding>,
    shell_edges: ShellRanks,
    shell_vertices: ShellRanks,
}

impl<'t> BodyClosures<'t> {
    pub(super) fn new(topology: &'t AsmHistoricalTopology) -> Self {
        let edges = KeyedRows::indexed(&topology.edge_vertices);
        let vertex_points = KeyedRows::indexed(&topology.vertex_points);
        Self {
            body_regions: KeyedRows::new(&topology.body_regions),
            region_shells: KeyedRows::new(&topology.region_shells),
            shell_faces: KeyedRows::new(&topology.shell_faces),
            shell_wire_edges: KeyedRows::new(&topology.shell_wire_edges),
            shell_free_vertices: KeyedRows::new(&topology.shell_free_vertices),
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::indexed(&topology.loop_coedges),
            coedges: KeyedRows::indexed(&topology.coedge_topology),
            face_surfaces: KeyedRows::indexed(&topology.face_surfaces),
            edge_curves: KeyedRows::new(&topology.edge_curves),
            coedge_pcurves: KeyedRows::new(&topology.coedge_pcurves),
            shell_edges: ShellRanks::new(&edges),
            shell_vertices: ShellRanks::new(&vertex_points),
            edges,
            vertex_points,
        }
    }

    /// Visit every entity of the topological closure of each of `bodies`,
    /// one body after another. `None` when the closure reads a relation or
    /// carrier the topology lacks.
    pub(super) fn walk(&mut self, bodies: &[i64], mut reach: impl FnMut(i64, i64)) -> Option<()> {
        let Self {
            body_regions,
            region_shells,
            shell_faces,
            shell_wire_edges,
            shell_free_vertices,
            face_loops,
            loop_coedges,
            coedges,
            edges,
            face_surfaces,
            edge_curves,
            coedge_pcurves,
            vertex_points,
            shell_edges,
            shell_vertices,
        } = self;
        for &body in bodies {
            reach(body, body);
            for &region in body_regions.members(body)? {
                reach(body, region);
                for &shell in region_shells.members(region)? {
                    reach(body, shell);
                    shell_edges.start_shell();
                    shell_vertices.start_shell();
                    for &edge in shell_wire_edges.members(shell)? {
                        shell_edges.visit(edges.rank(edge)?);
                    }
                    for &vertex in shell_free_vertices.members(shell)? {
                        shell_vertices.visit(vertex_points.rank(vertex)?);
                    }
                    for &face in shell_faces.members(shell)? {
                        reach(body, face);
                        let face_rank = face_surfaces.rank(face)?;
                        reach(body, face_surfaces.at(face_rank).carrier);
                        for &loop_ in &face_loops.get_at_rank(face, face_rank)?.member_refs {
                            reach(body, loop_);
                            for &coedge in loop_coedges.members(loop_)? {
                                reach(body, coedge);
                                let rank = coedges.rank(coedge)?;
                                shell_edges.visit(edges.rank(coedges.at(rank).edge)?);
                                if let Some(pcurve) = coedge_pcurves
                                    .get_at_rank(coedge, rank)
                                    .and_then(|binding| binding.carrier)
                                {
                                    reach(body, pcurve);
                                }
                            }
                        }
                    }
                    for &rank in &shell_edges.ranks {
                        let edge = edges.at(rank);
                        reach(body, edge.edge);
                        for vertex in [edge.start_vertex, edge.end_vertex] {
                            shell_vertices.visit(vertex_points.rank(vertex)?);
                        }
                        if let Some(curve) = edge_curves
                            .get_at_rank(edge.edge, rank)
                            .and_then(|binding| binding.carrier)
                        {
                            reach(body, curve);
                        }
                    }
                    for &rank in &shell_vertices.ranks {
                        let point = vertex_points.at(rank);
                        reach(body, point.entity);
                        reach(body, point.carrier);
                    }
                }
            }
        }
        Some(())
    }
}
