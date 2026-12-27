// SPDX-License-Identifier: Apache-2.0
//! The edges and the vertex positions on the boundary of a face in a
//! historical state.

use super::keyed_rows::{KeyedRows, LazyKeyedRows, Several};
use super::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPoint,
    AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_ir::math::Point3;

pub struct FaceBoundaries<'a> {
    pub face_loops: KeyedRows<'a, AsmHistoricalRelation>,
    pub loop_coedges: KeyedRows<'a, AsmHistoricalRelation>,
    pub coedges: KeyedRows<'a, AsmHistoricalCoedge>,
}

impl<'a> FaceBoundaries<'a> {
    pub fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::new(&topology.loop_coedges),
            coedges: KeyedRows::new(&topology.coedge_topology),
        }
    }

    pub fn face_loops(&self, face: i64) -> Result<Option<&'a [i64]>, Several> {
        Ok(self
            .face_loops
            .at_most_one(face)?
            .map(|relation| relation.member_refs.as_slice()))
    }

    pub fn loop_coedges(&self, loop_id: i64) -> Result<Option<&'a [i64]>, Several> {
        Ok(self
            .loop_coedges
            .at_most_one(loop_id)?
            .map(|relation| relation.member_refs.as_slice()))
    }

    pub fn coedge(&self, coedge: i64) -> Result<Option<&'a AsmHistoricalCoedge>, Several> {
        self.coedges.at_most_one(coedge)
    }

    pub fn stated_edges(&self, face: i64) -> impl Iterator<Item = i64> + '_ {
        self.face_loops
            .members(face)
            .unwrap_or_default()
            .iter()
            .flat_map(move |&loop_| self.loop_coedges.members(loop_).unwrap_or_default())
            .filter_map(move |&coedge| self.coedges.get(coedge))
            .map(|coedge| coedge.edge)
    }

    pub fn visit_complete_edges(
        &self,
        face: i64,
        visit: impl FnMut(i64) -> Option<()>,
    ) -> Option<()> {
        visit_sole_edges(
            face,
            |face| self.face_loops.sole(face),
            |loop_| self.loop_coedges.sole(loop_),
            |coedge| self.coedges.sole(coedge),
            visit,
        )
    }
}

/// Visit the edges of a face whose loops and coedges have one row each.
fn visit_sole_edges<'t>(
    face: i64,
    loops_of: impl Fn(i64) -> Option<&'t AsmHistoricalRelation>,
    coedges_of: impl Fn(i64) -> Option<&'t AsmHistoricalRelation>,
    coedge_of: impl Fn(i64) -> Option<&'t AsmHistoricalCoedge>,
    mut visit: impl FnMut(i64) -> Option<()>,
) -> Option<()> {
    for &loop_ in &loops_of(face)?.member_refs {
        for &coedge in &coedges_of(loop_)?.member_refs {
            visit(coedge_of(coedge)?.edge)?;
        }
    }
    Some(())
}

/// The rows from a face down to the points of its boundary, for a cache that
/// owns them. A table is sorted at its first lookup.
pub struct LazyFaceBoundaries {
    pub face_loops: LazyKeyedRows<AsmHistoricalRelation>,
    pub loop_coedges: LazyKeyedRows<AsmHistoricalRelation>,
    pub coedges: LazyKeyedRows<AsmHistoricalCoedge>,
    pub vertices: VertexPositions,
}

impl LazyFaceBoundaries {
    pub fn new(topology: &AsmHistoricalTopology) -> Self {
        Self {
            face_loops: LazyKeyedRows::new(&topology.face_loops),
            loop_coedges: LazyKeyedRows::new(&topology.loop_coedges),
            coedges: LazyKeyedRows::new(&topology.coedge_topology),
            vertices: VertexPositions::new(topology),
        }
    }

    pub fn visit_complete_edges(
        &self,
        face: i64,
        visit: impl FnMut(i64) -> Option<()>,
    ) -> Option<()> {
        visit_sole_edges(
            face,
            |face| self.face_loops.sole(face),
            |loop_| self.loop_coedges.sole(loop_),
            |coedge| self.coedges.sole(coedge),
            visit,
        )
    }
}

/// The positions of the vertices and the edge ends of a state, for the rows
/// that are sole.
pub struct VertexPositions {
    edges: LazyKeyedRows<AsmHistoricalEdge>,
    pub points: LazyKeyedRows<AsmHistoricalCarrierBinding>,
    pub positions: LazyKeyedRows<AsmHistoricalPoint>,
}

impl VertexPositions {
    pub fn new(topology: &AsmHistoricalTopology) -> Self {
        Self {
            edges: LazyKeyedRows::new(&topology.edge_vertices),
            points: LazyKeyedRows::new(&topology.vertex_points),
            positions: LazyKeyedRows::new(&topology.point_positions),
        }
    }

    pub fn position(&self, vertex: i64) -> Option<Point3> {
        stored_position(vertex, |v| self.points.sole(v), |p| self.positions.sole(p))
    }

    pub fn edge_ends(&self, edge: i64) -> Option<[Point3; 2]> {
        let [start, end] = ends(self.edges.sole(edge)?);
        Some([self.position(start)?, self.position(end)?])
    }
}

pub struct FacePoints<'a> {
    boundaries: FaceBoundaries<'a>,
    edges: KeyedRows<'a, AsmHistoricalEdge>,
    vertex_points: KeyedRows<'a, AsmHistoricalCarrierBinding>,
    positions: KeyedRows<'a, AsmHistoricalPoint>,
}

impl<'a> FacePoints<'a> {
    pub fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            boundaries: FaceBoundaries::new(topology),
            edges: KeyedRows::new(&topology.edge_vertices),
            vertex_points: KeyedRows::new(&topology.vertex_points),
            positions: KeyedRows::new(&topology.point_positions),
        }
    }

    pub const fn boundaries(&self) -> &FaceBoundaries<'a> {
        &self.boundaries
    }

    pub fn edge_vertices(&self, edge: i64) -> Result<Option<&'a AsmHistoricalEdge>, Several> {
        self.edges.at_most_one(edge)
    }

    pub fn sole_vertex_position(&self, vertex: i64) -> Option<Point3> {
        stored_position(
            vertex,
            |vertex| self.vertex_points.sole(vertex),
            |point| self.positions.sole(point),
        )
    }

    pub fn stated(&self, face: i64) -> Vec<Point3> {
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

    pub fn complete(&self, face: i64) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        let mut closed_edges_only = true;
        self.boundaries.visit_complete_edges(face, |edge| {
            let edge = self.edges.sole(edge)?;
            closed_edges_only &= edge.start_vertex == edge.end_vertex;
            for vertex in ends(edge) {
                push_distinct(&mut points, self.sole_vertex_position(vertex)?);
            }
            Some(())
        })?;
        (points.len() >= 3 || (closed_edges_only && !points.is_empty())).then_some(points)
    }

    pub fn visit_edges(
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
        stored_position(
            vertex,
            |vertex| self.vertex_points.first(vertex),
            |point| self.positions.first(point),
        )
    }
}

fn stored_position<'t>(
    vertex: i64,
    point_of: impl Fn(i64) -> Option<&'t AsmHistoricalCarrierBinding>,
    position_of: impl Fn(i64) -> Option<&'t AsmHistoricalPoint>,
) -> Option<Point3> {
    Some(position_of(point_of(vertex)?.carrier)?.position)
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
