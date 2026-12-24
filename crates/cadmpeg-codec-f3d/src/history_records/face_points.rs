// SPDX-License-Identifier: Apache-2.0
//! The edges and the vertex positions on the boundary of a face in a
//! historical state.

use super::keyed_rows::KeyedRows;
use super::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::Point3;
use std::collections::HashSet;

/// The rows of one state that lead from a face over its loops and coedges to
/// its boundary edges.
pub(crate) struct FaceBoundaries<'a> {
    pub(crate) face_loops: KeyedRows<'a, AsmHistoricalRelation>,
    pub(crate) loop_coedges: KeyedRows<'a, AsmHistoricalRelation>,
    pub(crate) coedges: KeyedRows<'a, AsmHistoricalCoedge>,
}

impl<'a> FaceBoundaries<'a> {
    pub(crate) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::new(&topology.loop_coedges),
            coedges: KeyedRows::new(&topology.coedge_topology),
        }
    }

    /// The edge of each coedge in the loops of `face`, once per coedge. A row
    /// that the state lacks gives no edge.
    pub(crate) fn stated_edges(&self, face: i64) -> impl Iterator<Item = i64> + '_ {
        self.face_loops
            .members(face)
            .unwrap_or_default()
            .iter()
            .flat_map(move |&loop_| self.loop_coedges.members(loop_).unwrap_or_default())
            .filter_map(move |&coedge| self.coedges.get(coedge))
            .map(|coedge| coedge.edge)
    }

    /// The boundary edges of `face`, or `None` where the state lacks or
    /// repeats a row that leads to one of them.
    pub(crate) fn complete_edges(&self, face: i64) -> Option<HashSet<i64, FastBuildHasher>> {
        let mut edges = HashSet::default();
        for &loop_ in &self.face_loops.sole(face)?.member_refs {
            for &coedge in &self.loop_coedges.sole(loop_)?.member_refs {
                edges.insert(self.coedges.sole(coedge)?.edge);
            }
        }
        Some(edges)
    }
}

/// The rows that lead from a face to the positions of its boundary vertices.
/// Among rows that share a key the first one counts.
pub(crate) struct FacePoints<'a> {
    boundaries: FaceBoundaries<'a>,
    edges: KeyedRows<'a, AsmHistoricalEdge>,
    vertex_points: KeyedRows<'a, AsmHistoricalCarrierBinding>,
    positions: KeyedRows<'a, AsmHistoricalPoint>,
}

impl<'a> FacePoints<'a> {
    pub(crate) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            boundaries: FaceBoundaries::new(topology),
            edges: KeyedRows::new(&topology.edge_vertices),
            vertex_points: KeyedRows::new(&topology.vertex_points),
            positions: KeyedRows::new(&topology.point_positions),
        }
    }

    /// The distinct vertex positions that the state holds for `face`, in
    /// boundary order. A missing row gives no position.
    pub(crate) fn stated(&self, face: i64) -> Vec<Point3> {
        let mut points = Vec::new();
        self.visit_edges(face, |edge| {
            let edge = edge.and_then(|edge| self.edges.first(edge));
            for vertex in edge.into_iter().flat_map(ends) {
                if let Some(position) = self.position(vertex) {
                    push_distinct(&mut points, position);
                }
            }
            Some(())
        });
        points
    }

    /// The distinct vertex positions of `face` in boundary order, where the
    /// state holds every row and the positions bound a face: three positions
    /// span a polygon, and a boundary of closed edges, such as full circles,
    /// has one vertex per edge.
    pub(crate) fn complete(&self, face: i64) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        let mut closed_edges_only = true;
        self.visit_edges(face, |edge| {
            let edge = self.edges.first(edge?)?;
            closed_edges_only &= edge.start_vertex == edge.end_vertex;
            for vertex in ends(edge) {
                push_distinct(&mut points, self.position(vertex)?);
            }
            Some(())
        })?;
        (points.len() >= 3 || (closed_edges_only && !points.is_empty())).then_some(points)
    }

    /// Give `visit` the edge of each coedge in the loops of `face`, or `None`
    /// for a row that the state lacks. The walk stops when `visit` gives `None`.
    pub(crate) fn visit_edges(
        &self,
        face: i64,
        mut visit: impl FnMut(Option<i64>) -> Option<()>,
    ) -> Option<()> {
        let Some(loops) = self.boundaries.face_loops.first(face) else {
            return visit(None);
        };
        for &loop_ in &loops.member_refs {
            let Some(coedges) = self.boundaries.loop_coedges.first(loop_) else {
                visit(None)?;
                continue;
            };
            for &coedge in &coedges.member_refs {
                let coedge = self.boundaries.coedges.first(coedge);
                visit(coedge.map(|coedge| coedge.edge))?;
            }
        }
        Some(())
    }

    fn position(&self, vertex: i64) -> Option<Point3> {
        let point = self.vertex_points.first(vertex)?.carrier;
        Some(self.positions.first(point)?.position)
    }
}

fn ends(edge: &AsmHistoricalEdge) -> [i64; 2] {
    [edge.start_vertex, edge.end_vertex]
}

fn push_distinct(points: &mut Vec<Point3>, position: Point3) {
    if !points.contains(&position) {
        points.push(position);
    }
}

#[cfg(test)]
mod tests;
