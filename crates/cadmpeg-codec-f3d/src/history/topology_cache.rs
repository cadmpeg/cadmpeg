// SPDX-License-Identifier: Apache-2.0
//! Cache the topology indexes used by historical face and edge recipes.
use super::cache::SnapshotCache;
use super::loop_index::LoopIndex;
use super::selection::EdgeContextIndex;
use super::topology_rows::KeyedRows;
use crate::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology};
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

pub(super) type EdgeEndpoints = FastMap<i64, Option<[i64; 2]>>;

pub(super) type BoundaryEdges = FastMap<i64, FastSet<i64>>;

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
        let boundaries = complete_face_boundaries(topology);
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
    let mut endpoints = FastMap::default();
    for edge in &topology.edge_vertices {
        endpoints
            .entry(edge.edge)
            .and_modify(|value| *value = None)
            .or_insert(Some([edge.start_vertex, edge.end_vertex]));
    }
    endpoints
}

/// The rows of one state that lead from a face over its loops and coedges to
/// its boundary edges.
pub(super) struct FaceBoundaries<'a> {
    pub(super) face_loops: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) loop_coedges: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) coedges: KeyedRows<'a, AsmHistoricalCoedge>,
}

impl<'a> FaceBoundaries<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::new(&topology.loop_coedges),
            coedges: KeyedRows::new(&topology.coedge_topology),
        }
    }

    /// The edge of each coedge in the loops of `face`, once per coedge. A row
    /// that the state lacks gives no edge.
    pub(super) fn stated_edges(&self, face: i64) -> impl Iterator<Item = i64> + '_ {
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
    fn complete_edges(&self, face: i64) -> Option<FastSet<i64>> {
        let mut edges = FastSet::default();
        for &loop_ in &self.face_loops.sole(face)?.member_refs {
            for &coedge in &self.loop_coedges.sole(loop_)?.member_refs {
                edges.insert(self.coedges.sole(coedge)?.edge);
            }
        }
        Some(edges)
    }
}

/// The boundary edges of each face of `topology` that has them complete.
pub(super) fn complete_face_boundaries(topology: &AsmHistoricalTopology) -> BoundaryEdges {
    let boundaries = FaceBoundaries {
        face_loops: KeyedRows::indexed(&topology.face_loops),
        loop_coedges: KeyedRows::indexed(&topology.loop_coedges),
        coedges: KeyedRows::indexed(&topology.coedge_topology),
    };
    topology
        .faces
        .iter()
        .filter_map(|&face| Some((face, boundaries.complete_edges(face)?)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{complete_face_boundaries, FaceBoundaries};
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
        let complete = complete_face_boundaries(&topology);
        assert_eq!(complete.len(), 1);
        assert_eq!(complete[&1], [5, 6].into_iter().collect());

        let boundaries = FaceBoundaries::new(&topology);
        let stated = |face| boundaries.stated_edges(face).collect::<Vec<_>>();
        assert_eq!(stated(1), [5, 6]);
        assert_eq!(stated(2), [7]);
        assert_eq!(stated(3), [8]);
        assert_eq!(stated(4), [9]);
        assert!(stated(5).is_empty());
    }
}
