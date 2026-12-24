// SPDX-License-Identifier: Apache-2.0
//! Cache the topology indexes used by historical face and edge recipes.
use super::cache::SnapshotCache;
use super::loop_index::LoopIndex;
use super::selection::EdgeContextIndex;
use super::topology_rows::unique_rows;
use crate::history_records::face_points::FaceBoundaries;
use crate::history_records::keyed_rows::KeyedRows;
use crate::history_records::AsmHistoricalTopology;
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

pub(super) type EdgeEndpoints = FastMap<i64, Option<[i64; 2]>>;

/// The boundary edges of each face that has them complete, in ascending order
/// and once each.
#[derive(Default)]
pub(super) struct BoundaryEdges {
    edges: Vec<i64>,
    ranges: FastMap<i64, std::ops::Range<usize>>,
}

impl BoundaryEdges {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let rows = FaceBoundaries {
            face_loops: KeyedRows::indexed(&topology.face_loops),
            loop_coedges: KeyedRows::indexed(&topology.loop_coedges),
            coedges: KeyedRows::indexed(&topology.coedge_topology),
        };
        let mut boundaries = Self {
            edges: Vec::with_capacity(topology.coedge_topology.len()),
            ranges: FastMap::with_capacity_and_hasher(
                topology.faces.len(),
                std::hash::BuildHasherDefault::default(),
            ),
        };
        for &face in &topology.faces {
            let start = boundaries.edges.len();
            let complete = rows.visit_complete_edges(face, |edge| boundaries.edges.push(edge));
            if complete.is_some() {
                boundaries.close(face, start);
            } else {
                boundaries.edges.truncate(start);
            }
        }
        boundaries
    }

    /// Make the edges from `start` on the boundary of `face`.
    fn close(&mut self, face: i64, start: usize) {
        self.edges[start..].sort_unstable();
        let mut end = start;
        for at in start..self.edges.len() {
            if end == start || self.edges[at] != self.edges[end - 1] {
                self.edges[end] = self.edges[at];
                end += 1;
            }
        }
        self.edges.truncate(end);
        self.ranges.insert(face, start..end);
    }

    pub(super) fn get(&self, face: i64) -> Option<&[i64]> {
        self.edges.get(self.ranges.get(&face)?.clone())
    }

    pub(super) fn contains(&self, face: i64) -> bool {
        self.ranges.contains_key(&face)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (i64, &[i64])> {
        self.ranges
            .iter()
            .map(|(&face, range)| (face, &self.edges[range.clone()]))
    }

    /// The edges that the boundaries of `left` and `right` share, in ascending
    /// order. A face without a complete boundary shares none.
    pub(super) fn shared(&self, left: i64, right: i64) -> impl Iterator<Item = i64> + '_ {
        let mut right = self
            .get(right)
            .unwrap_or_default()
            .iter()
            .copied()
            .peekable();
        self.get(left)
            .unwrap_or_default()
            .iter()
            .copied()
            .filter(move |edge| {
                while right.next_if(|other| other < edge).is_some() {}
                right.next_if_eq(edge).is_some()
            })
    }
}

/// The last boundary of a repeated face counts.
#[cfg(test)]
impl FromIterator<(i64, Vec<i64>)> for BoundaryEdges {
    fn from_iter<I: IntoIterator<Item = (i64, Vec<i64>)>>(faces: I) -> Self {
        let mut boundaries = Self::default();
        for (face, edges) in faces {
            let start = boundaries.edges.len();
            boundaries.edges.extend(edges);
            boundaries.close(face, start);
        }
        boundaries
    }
}

#[derive(Default)]
pub(super) struct TopologyQueryCache<'a> {
    pub(super) vertices: SnapshotCache<'a, AsmHistoricalTopology, VertexBoundaryIndex>,
    pub(super) endpoints: SnapshotCache<'a, AsmHistoricalTopology, EdgeEndpoints>,
    pub(super) boundaries: SnapshotCache<'a, AsmHistoricalTopology, FaceBoundaries<'a>>,
    pub(super) loops: SnapshotCache<'a, AsmHistoricalTopology, LoopIndex<'a>>,
    pub(super) edge_contexts: SnapshotCache<'a, AsmHistoricalTopology, EdgeContextIndex<'a>>,
    pub(super) face_recipes:
        SnapshotCache<'a, AsmHistoricalTopology, super::face_recipe::FaceRecipeIndex>,
}

pub(super) struct VertexBoundaryIndex {
    pub(super) boundaries: BoundaryEdges,
    pub(super) vertices: FastSet<i64>,
    pub(super) faces: FastSet<i64>,
}
impl VertexBoundaryIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let boundaries = BoundaryEdges::new(topology);
        let vertices = topology.vertices.iter().copied().collect::<FastSet<_>>();

        let faces = topology.faces.iter().copied().collect::<FastSet<_>>();
        Self {
            boundaries,
            vertices,
            faces,
        }
    }
}

pub(super) fn endpoint_index(topology: &AsmHistoricalTopology) -> EdgeEndpoints {
    unique_rows(
        topology
            .edge_vertices
            .iter()
            .map(|edge| (edge.edge, [edge.start_vertex, edge.end_vertex])),
    )
}

#[cfg(test)]
mod tests {
    use super::{BoundaryEdges, FaceBoundaries};
    use crate::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };

    #[test]
    fn a_face_with_a_missing_or_repeated_row_has_no_complete_boundary() {
        let relation = |owner_ref, member_refs: &[i64]| AsmHistoricalRelation {
            owner_ref,
            member_refs: member_refs.to_vec(),
        };
        let coedge = |coedge, edge| AsmHistoricalCoedge {
            coedge,
            owner_loop: 0,
            edge,
            next: coedge,
            previous: coedge,
            radial_next: coedge,
        };
        let topology = AsmHistoricalTopology {
            faces: vec![1, 2, 3, 4].into(),
            face_loops: vec![
                relation(1, &[10]),
                relation(2, &[20, 21]),
                relation(3, &[30]),
                relation(4, &[40]),
            ]
            .into(),
            loop_coedges: vec![
                relation(10, &[100, 101]),
                relation(20, &[200]),
                relation(30, &[300]),
                relation(40, &[400, 401]),
            ]
            .into(),
            coedge_topology: vec![
                coedge(401, 9),
                coedge(100, 5),
                coedge(101, 6),
                coedge(200, 7),
                coedge(300, 8),
                coedge(300, 8),
            ]
            .into(),
            ..Default::default()
        };
        let complete = BoundaryEdges::new(&topology);
        assert_eq!(complete.iter().collect::<Vec<_>>(), [(1, &[5, 6][..])]);
        assert_eq!(
            [1, 2, 5].map(|face| complete.contains(face)),
            [true, false, false]
        );

        let boundaries = FaceBoundaries::new(&topology);
        let stated = |face| boundaries.stated_edges(face).collect::<Vec<_>>();
        assert_eq!(stated(1), [5, 6]);
        assert_eq!(stated(2), [7]);
        assert_eq!(stated(3), [8]);
        assert_eq!(stated(4), [9]);
        assert!(stated(5).is_empty());
    }

    #[test]
    fn two_faces_share_the_edges_of_both_boundaries() {
        let boundaries = BoundaryEdges::from_iter([
            (1, vec![7, 3, 5, 3]),
            (2, vec![9, 5, 7, 8]),
            (3, vec![4]),
            (4, vec![]),
        ]);
        let shared = |left, right| boundaries.shared(left, right).collect::<Vec<_>>();
        assert_eq!(boundaries.get(1), Some(&[3, 5, 7][..]));
        assert_eq!(shared(1, 2), [5, 7]);
        assert_eq!(shared(2, 1), [5, 7]);
        assert!(shared(1, 3).is_empty());
        assert!(shared(1, 4).is_empty());
        assert!(shared(1, 9).is_empty());
        assert_eq!(boundaries.get(4), Some(&[][..]));
    }
}
