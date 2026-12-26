//! The edge rows, trim records, and closed face boundaries of standard nested
//! CATIA V5 B-rep streams.

use crate::families::standard::trim_packet::TrimPacket;
use crate::solve::closed_walk::closes;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector};

/// The big-endian handles of one counted edge row, at least two.
pub(crate) type EdgeRow = Vec<u32>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrimRecord {
    pub(crate) packet: TrimPacket,
    pub(super) frame_vector: Option<FiniteVector<3>>,
}

/// One physical edge's use within a face boundary ([spec §5.4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#54-physical-edge-identity-and-portvertex-collapse)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CoedgeUse {
    pub(crate) edge_row: usize,
    pub(crate) reversed: bool,
    pub(crate) start_vertex: usize,
    pub(crate) end_vertex: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Boundary {
    coedges: Vec<CoedgeUse>,
}

impl Boundary {
    pub(super) fn new(rows: &[(usize, bool)], edge_vertices: &[[usize; 2]]) -> Option<Self> {
        let mut coedges = Vec::with_capacity(rows.len());
        for &(edge_row, reversed) in rows {
            let &[first, last] = edge_vertices.get(edge_row)?;
            let [start_vertex, end_vertex] = if reversed {
                [last, first]
            } else {
                [first, last]
            };
            coedges.push(CoedgeUse {
                edge_row,
                reversed,
                start_vertex,
                end_vertex,
            });
        }
        let ends: Vec<_> = coedges
            .iter()
            .map(|coedge| [coedge.start_vertex, coedge.end_vertex])
            .collect();
        closes(&ends).then_some(Self { coedges })
    }

    pub(crate) fn coedges(&self) -> &[CoedgeUse] {
        &self.coedges
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FaceTopology {
    boundaries: Vec<Boundary>,
}

impl FaceTopology {
    pub(crate) fn boundaries(&self) -> &[Boundary] {
        &self.boundaries
    }
}

/// The closed face boundaries of one face run on its counted edge rows and
/// vertices ([spec §5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#5-standard-nested-v5_cfv2-topology-spine)).
#[derive(Debug, PartialEq)]
pub(crate) struct StandardTopology {
    faces: Vec<FaceTopology>,
    edge_vertices: Vec<[usize; 2]>,
    vertex_points: Vec<FinitePoint3>,
}

impl StandardTopology {
    pub(in crate::families::standard) fn new(
        faces: &[Vec<Vec<(usize, bool)>>],
        edge_vertices: Vec<[usize; 2]>,
        vertex_points: Vec<FinitePoint3>,
    ) -> Option<Self> {
        if edge_vertices
            .iter()
            .flatten()
            .any(|vertex| *vertex >= vertex_points.len())
        {
            return None;
        }
        let faces = faces
            .iter()
            .map(|boundaries| {
                let boundaries = boundaries
                    .iter()
                    .map(|rows| Boundary::new(rows, &edge_vertices))
                    .collect::<Option<_>>()?;
                Some(FaceTopology { boundaries })
            })
            .collect::<Option<_>>()?;
        Some(Self {
            faces,
            edge_vertices,
            vertex_points,
        })
    }

    pub(crate) fn faces(&self) -> &[FaceTopology] {
        &self.faces
    }

    /// The stored vertices at the first and the last handle of each counted
    /// edge row, in table order ([spec §5.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/catia.md#52-spine-grammar)).
    pub(crate) fn edge_vertices(&self) -> &[[usize; 2]] {
        &self.edge_vertices
    }

    /// The counted `05 08 01` vertex coordinates in table order.
    pub(crate) fn vertex_points(&self) -> &[FinitePoint3] {
        &self.vertex_points
    }

    pub(super) fn face_components(&self) -> Vec<Vec<usize>> {
        let uses = self.faces.iter().enumerate().flat_map(|(face, topology)| {
            topology
                .boundaries
                .iter()
                .flat_map(Boundary::coedges)
                .map(move |coedge| (face, coedge.edge_row))
        });
        disjoint_set::groups(&disjoint_set::labels(self.faces.len(), uses))
    }
}

#[cfg(test)]
mod tests;
