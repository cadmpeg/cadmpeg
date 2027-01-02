// SPDX-License-Identifier: Apache-2.0
//! Cache the topology indexes used by historical face and edge recipes.
use super::cache::SnapshotCache;
use super::selection::EdgeContextIndex;
use cadmpeg_f3d_native::history_records::face_points::{FaceBoundaries, LazyFaceBoundaries};
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::{unique_rows, LazyKeyedRows};
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
#[cfg(test)]
use std::ops::Range;
use std::sync::{Arc, OnceLock};

pub(super) type EdgeEndpoints = FastMap<i64, Option<[i64; 2]>>;

struct LazyBoundarySource {
    faces: LazyKeyedRows<i64>,
    boundaries: LazyFaceBoundaries,
}

impl LazyBoundarySource {
    fn new(topology: &AsmHistoricalTopology) -> Self {
        Self {
            faces: LazyKeyedRows::new(&topology.faces),
            boundaries: LazyFaceBoundaries::new(topology),
        }
    }

    fn compute_edges(&self, face: i64) -> Option<Box<[i64]>> {
        let mut edges = Vec::new();
        super::face_boundaries::fill_complete_face_edges(&mut edges, |push| {
            self.boundaries.visit_complete_edges(face, push)
        })?;
        Some(edges.into_boxed_slice())
    }
}

type BoundarySlots = Box<[OnceLock<Option<Box<[i64]>>>]>;

enum BoundaryEdgesInner {
    Lazy {
        source: Arc<LazyBoundarySource>,
        slots: OnceLock<BoundarySlots>,
    },
    #[cfg(test)]
    Eager {
        edges: Vec<i64>,
        ranges: FastMap<i64, Range<usize>>,
    },
}

pub(super) struct BoundaryEdges {
    inner: BoundaryEdgesInner,
}

impl Default for BoundaryEdges {
    fn default() -> Self {
        Self::new(&AsmHistoricalTopology::default())
    }
}

impl BoundaryEdges {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        Self {
            inner: BoundaryEdgesInner::Lazy {
                source: Arc::new(LazyBoundarySource::new(topology)),
                slots: OnceLock::new(),
            },
        }
    }

    pub(super) fn get(&self, face: i64) -> Option<&[i64]> {
        match &self.inner {
            BoundaryEdgesInner::Lazy { source, slots } => {
                let slots = slots.get_or_init(|| {
                    source.faces.ensure_dense();
                    source.boundaries.face_loops.ensure_dense();
                    source.boundaries.loop_coedges.ensure_dense();
                    source.boundaries.coedges.ensure_dense();
                    (0..source.faces.rows().len())
                        .map(|_| OnceLock::new())
                        .collect()
                });
                let rank = source.faces.first_rank(face)?;
                slots[rank]
                    .get_or_init(|| source.compute_edges(face))
                    .as_deref()
            }
            #[cfg(test)]
            BoundaryEdgesInner::Eager { edges, ranges } => edges.get(ranges.get(&face)?.clone()),
        }
    }

    pub(super) fn contains(&self, face: i64) -> bool {
        self.get(face).is_some()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (i64, &[i64])> {
        let items: Vec<(i64, &[i64])> = match &self.inner {
            BoundaryEdgesInner::Lazy { source, .. } => {
                let mut seen = FastSet::default();
                source
                    .faces
                    .rows()
                    .iter()
                    .copied()
                    .filter(|&face| seen.insert(face))
                    .filter_map(|face| Some((face, self.get(face)?)))
                    .collect()
            }
            #[cfg(test)]
            BoundaryEdgesInner::Eager { edges, ranges } => ranges
                .iter()
                .map(|(&face, range)| (face, &edges[range.clone()]))
                .collect(),
        };
        items.into_iter()
    }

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
        let mut edges = Vec::new();
        let mut ranges: FastMap<i64, Range<usize>> = FastMap::default();
        for (face, mut face_edges) in faces {
            let start = edges.len();
            face_edges.sort_unstable();
            face_edges.dedup();
            edges.extend(face_edges);
            let end = edges.len();
            ranges.insert(face, start..end);
        }
        Self {
            inner: BoundaryEdgesInner::Eager { edges, ranges },
        }
    }
}

#[derive(Default)]
pub(super) struct TopologyQueryCache<'a> {
    pub(super) vertices: SnapshotCache<'a, AsmHistoricalTopology, VertexBoundaryIndex>,
    pub(super) endpoints: SnapshotCache<'a, AsmHistoricalTopology, EdgeEndpoints>,
    pub(super) boundaries: SnapshotCache<'a, AsmHistoricalTopology, FaceBoundaries<'a>>,
    pub(super) loops: SnapshotCache<'a, AsmHistoricalTopology, LazyFaceBoundaries>,
    pub(super) edge_contexts: SnapshotCache<'a, AsmHistoricalTopology, EdgeContextIndex>,
    pub(super) face_recipes:
        SnapshotCache<'a, AsmHistoricalTopology, super::face_recipe::FaceRecipeIndex>,
    shared: Option<Arc<super::state_index::StateIndex>>,
}

impl<'a> TopologyQueryCache<'a> {
    pub(super) fn with_state(state: Arc<super::state_index::StateIndex>) -> Self {
        Self {
            shared: Some(state),
            ..Self::default()
        }
    }

    pub(super) fn shared_state(&self) -> Option<&super::state_index::StateIndex> {
        self.shared.as_deref()
    }

    pub(super) fn shared_state_arc(&self) -> Option<Arc<super::state_index::StateIndex>> {
        self.shared.as_ref().map(Arc::clone)
    }

    pub(super) fn pick_tags(
        &self,
        topology: &AsmHistoricalTopology,
    ) -> Option<&super::pick_tags::PickTagIndex> {
        self.shared.as_ref().map(|state| state.pick_tags(topology))
    }

    pub(super) fn edge_context(
        &mut self,
        topology: &'a AsmHistoricalTopology,
    ) -> &EdgeContextIndex {
        if let Some(state) = &self.shared {
            return state.edge_contexts(topology);
        }
        self.edge_contexts.get(topology, EdgeContextIndex::new)
    }

    pub(super) fn face_recipe(
        &mut self,
        topology: &'a AsmHistoricalTopology,
    ) -> &super::face_recipe::FaceRecipeIndex {
        if let Some(state) = &self.shared {
            return state.face_recipes(topology);
        }
        self.face_recipes
            .get(topology, super::face_recipe::FaceRecipeIndex::new)
    }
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
    use cadmpeg_f3d_native::history_records::{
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

    #[test]
    fn single_probe_boundary_rows_match_sorted_unsorted_and_duplicate_faces() {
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
        let mut topology = AsmHistoricalTopology {
            faces: vec![1, 1, 2, 3].into(),
            face_loops: vec![relation(1, &[10]), relation(2, &[20]), relation(3, &[30])].into(),
            loop_coedges: vec![
                relation(10, &[100, 101]),
                relation(20, &[200]),
                relation(30, &[300]),
                relation(30, &[301]),
            ]
            .into(),
            coedge_topology: vec![
                coedge(100, 5),
                coedge(101, 6),
                coedge(200, 7),
                coedge(300, 8),
                coedge(301, 9),
            ]
            .into(),
            ..Default::default()
        };
        let sorted = BoundaryEdges::new(&topology);
        topology.faces.reverse();
        topology.face_loops.reverse();
        topology.loop_coedges.reverse();
        topology.coedge_topology.reverse();
        let unsorted = BoundaryEdges::new(&topology);
        for face in [1, 2, 3, 4] {
            assert_eq!(sorted.get(face), unsorted.get(face));
        }
        assert_eq!(sorted.get(1), Some(&[5, 6][..]));
        assert_eq!(sorted.get(2), Some(&[7][..]));
        assert_eq!(sorted.get(3), None);
        assert_eq!(sorted.get(4), None);
    }
}
