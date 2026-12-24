// SPDX-License-Identifier: Apache-2.0
//! Cache the topology indexes used by historical face and edge recipes.
use super::cache::SnapshotCache;
use super::loop_index::LoopIndex;
use super::selection::EdgeContextIndex;
use crate::history_records::{AsmHistoricalRelation, AsmHistoricalRow, AsmHistoricalTopology};
use std::collections::{HashMap, HashSet};

type FastMap<K, V> = HashMap<K, V, cadmpeg_ir::index::FastBuildHasher>;
type FastSet<T> = HashSet<T, cadmpeg_ir::index::FastBuildHasher>;

pub(super) type EdgeEndpoints = FastMap<i64, Option<[i64; 2]>>;

pub(super) type BoundaryEdges = FastMap<i64, FastSet<i64>>;

#[derive(Default)]
pub(super) struct TopologyQueryCache<'a> {
    pub(super) vertices: SnapshotCache<'a, AsmHistoricalTopology, VertexBoundaryIndex>,
    pub(super) endpoints: SnapshotCache<'a, AsmHistoricalTopology, EdgeEndpoints>,
    pub(super) boundaries: SnapshotCache<'a, AsmHistoricalTopology, FaceBoundaries>,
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
        let boundaries = super::treatment_candidates::face_boundary_edge_index(topology);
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

/// The boundary edges of each face. Families keyed strictly in order are
/// searched in place; any other topology is indexed once.
pub(super) enum FaceBoundaries {
    Keyed,
    Indexed(BoundaryEdges),
}

impl FaceBoundaries {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        if strictly_keyed(&topology.face_loops)
            && strictly_keyed(&topology.loop_coedges)
            && strictly_keyed(&topology.coedge_topology)
        {
            Self::Keyed
        } else {
            Self::Indexed(aggregate_boundaries(topology))
        }
    }

    /// Append the boundary edges of `face`, possibly with repeats.
    pub(super) fn extend(&self, topology: &AsmHistoricalTopology, face: i64, edges: &mut Vec<i64>) {
        match self {
            Self::Indexed(index) => edges.extend(index.get(&face).into_iter().flatten().copied()),
            Self::Keyed => {
                for &loop_slot in members(&topology.face_loops, face) {
                    for &coedge in members(&topology.loop_coedges, loop_slot) {
                        edges.extend(keyed(&topology.coedge_topology, coedge).map(|row| row.edge));
                    }
                }
            }
        }
    }
}

fn strictly_keyed<R: AsmHistoricalRow>(rows: &[R]) -> bool {
    rows.is_sorted_by(|older, newer| older.key() < newer.key())
}

fn keyed<R: AsmHistoricalRow>(rows: &[R], key: i64) -> Option<&R> {
    rows.binary_search_by_key(&key, R::key)
        .ok()
        .map(|index| &rows[index])
}

fn members(relations: &[AsmHistoricalRelation], owner: i64) -> &[i64] {
    keyed(relations, owner).map_or(&[], |relation| relation.member_refs.as_slice())
}

fn aggregate_boundaries(topology: &AsmHistoricalTopology) -> BoundaryEdges {
    let mut loop_coedges: FastMap<_, Vec<_>> = FastMap::default();
    for relation in &topology.loop_coedges {
        for member in &relation.member_refs {
            loop_coedges
                .entry(relation.owner_ref)
                .or_default()
                .push(*member);
        }
    }
    let mut coedge_edges: FastMap<_, Vec<_>> = FastMap::default();
    for coedge in &topology.coedge_topology {
        coedge_edges
            .entry(coedge.coedge)
            .or_default()
            .push(coedge.edge);
    }
    let mut boundaries = FastMap::<i64, FastSet<i64>>::default();
    for relation in &topology.face_loops {
        let edges = boundaries.entry(relation.owner_ref).or_default();
        for loop_slot in &relation.member_refs {
            for coedge in loop_coedges.get(loop_slot).into_iter().flatten() {
                for edge in coedge_edges.get(coedge).into_iter().flatten() {
                    edges.insert(*edge);
                }
            }
        }
    }
    boundaries
}
