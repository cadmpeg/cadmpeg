// SPDX-License-Identifier: Apache-2.0
//! The vertex positions on the boundary of a face in a historical state.

use super::topology_cache::FaceBoundaries;
use super::topology_rows::KeyedRows;
use crate::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalPoint, AsmHistoricalTopology,
};
use cadmpeg_ir::math::Point3;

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
    pub(super) fn visit_edges(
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
