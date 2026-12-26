// SPDX-License-Identifier: Apache-2.0
//! Cache the topology indexes used by historical face and edge recipes.
use super::cache::SnapshotCache;
use super::loop_index::LoopIndex;
use super::selection::EdgeContextIndex;
use cadmpeg_f3d_native::history_records::face_points::FaceBoundaries;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::unique_rows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalRow, AsmHistoricalTopology,
    PagedSlots, SharedVec,
};
#[cfg(test)]
use std::ops::Range;
use std::sync::{Arc, OnceLock};

pub(super) type EdgeEndpoints = FastMap<i64, Option<[i64; 2]>>;

struct DenseBlock {
    first: usize,
    keys: u64,
}

struct DenseIndex {
    first: i64,
    blocks: Vec<DenseBlock>,
}

pub(super) enum KeyStatus<T> {
    Absent,
    Sole(T),
    Duplicate,
}

pub(super) struct SortedTable<T> {
    pub(super) rows: SharedVec<T>,
    order: OnceLock<Option<Vec<usize>>>,
    dense: OnceLock<Option<DenseIndex>>,
}

impl<T: AsmHistoricalRow> SortedTable<T> {
    pub(super) fn new(rows: &SharedVec<T>) -> Self {
        Self {
            rows: rows.clone(),
            order: OnceLock::new(),
            dense: OnceLock::new(),
        }
    }

    fn order(&self) -> Option<&[usize]> {
        self.order
            .get_or_init(|| {
                (!self.rows.in_key_order()).then(|| {
                    let mut order: Vec<usize> = (0..self.rows.len()).collect();
                    order.sort_by_key(|&index| self.rows[index].key());
                    order
                })
            })
            .as_deref()
    }

    pub(super) fn ensure_dense(&self) {
        self.dense.get_or_init(|| {
            if self.rows.len() < 64 || !self.rows.in_key_order() {
                return None;
            }
            let first = self.rows[0].key();
            let span = self.rows[self.rows.len() - 1].key().abs_diff(first);
            let count = usize::try_from(span / 64 + 1).ok()?;
            if count > self.rows.len() / 2 {
                return None;
            }
            let mut blocks = Vec::new();
            drop(blocks.try_reserve(count));
            for (rank, row) in self.rows.iter().enumerate() {
                let offset = row.key().abs_diff(first);
                let index = usize::try_from(offset / 64).ok()?;
                while blocks.len() <= index {
                    blocks.push(DenseBlock {
                        first: rank,
                        keys: 0,
                    });
                }
                let bit = 1_u64 << (offset % 64);
                if blocks[index].keys & bit != 0 {
                    return None;
                }
                blocks[index].keys |= bit;
            }
            Some(DenseIndex { first, blocks })
        });
    }

    #[inline]
    pub(super) fn has_dense(&self) -> bool {
        self.dense.get().is_some_and(Option::is_some)
    }

    #[inline]
    pub(super) fn dense_rank(&self, key: i64) -> Option<usize> {
        let dense = self.dense.get()?.as_ref()?;
        if key < dense.first {
            return None;
        }
        let offset = key.abs_diff(dense.first);
        let block = usize::try_from(offset / 64)
            .ok()
            .and_then(|idx| dense.blocks.get(idx))?;
        let bit = 1_u64 << (offset % 64);
        if block.keys & bit == 0 {
            return None;
        }
        let preceding = usize::try_from((block.keys & (bit - 1)).count_ones()).ok()?;
        Some(block.first + preceding)
    }

    #[inline]
    pub(super) fn sole_status(&self, key: i64) -> KeyStatus<&T> {
        if let Some(Some(dense)) = self.dense.get() {
            if key < dense.first {
                return KeyStatus::Absent;
            }
            let offset = key.abs_diff(dense.first);
            let Some(block) = usize::try_from(offset / 64)
                .ok()
                .and_then(|idx| dense.blocks.get(idx))
            else {
                return KeyStatus::Absent;
            };
            let bit = 1_u64 << (offset % 64);
            if block.keys & bit == 0 {
                return KeyStatus::Absent;
            }
            let Ok(preceding) = usize::try_from((block.keys & (bit - 1)).count_ones()) else {
                return KeyStatus::Absent;
            };
            return KeyStatus::Sole(&self.rows[block.first + preceding]);
        }
        if let Some(order) = self.order() {
            let Ok(pos) = order.binary_search_by_key(&key, |&index| self.rows[index].key()) else {
                return KeyStatus::Absent;
            };
            let dup_left = pos > 0 && self.rows[order[pos - 1]].key() == key;
            let dup_right = pos + 1 < order.len() && self.rows[order[pos + 1]].key() == key;
            return if dup_left || dup_right {
                KeyStatus::Duplicate
            } else {
                KeyStatus::Sole(&self.rows[order[pos]])
            };
        }
        let pages = self.rows.pages();
        if let [flat] = pages {
            let Ok(idx) = flat.binary_search_by_key(&key, AsmHistoricalRow::key) else {
                return KeyStatus::Absent;
            };
            let dup_left = idx > 0 && flat[idx - 1].key() == key;
            let dup_right = idx + 1 < flat.len() && flat[idx + 1].key() == key;
            return if dup_left || dup_right {
                KeyStatus::Duplicate
            } else {
                KeyStatus::Sole(&flat[idx])
            };
        }
        let Ok(idx) = self.rows.binary_search_by_key(&key, AsmHistoricalRow::key) else {
            return KeyStatus::Absent;
        };
        let dup_left = idx > 0 && self.rows[idx - 1].key() == key;
        let dup_right = idx + 1 < self.rows.len() && self.rows[idx + 1].key() == key;
        if dup_left || dup_right {
            KeyStatus::Duplicate
        } else {
            KeyStatus::Sole(&self.rows[idx])
        }
    }

    #[inline]
    pub(super) fn sole(&self, key: i64) -> Option<&T> {
        match self.sole_status(key) {
            KeyStatus::Sole(row) => Some(row),
            KeyStatus::Absent | KeyStatus::Duplicate => None,
        }
    }
}

struct LazyBoundarySource {
    faces: PagedSlots,
    faces_order: OnceLock<Option<Vec<usize>>>,
    face_loops: SortedTable<AsmHistoricalRelation>,
    loop_coedges: SortedTable<AsmHistoricalRelation>,
    coedges: SortedTable<AsmHistoricalCoedge>,
}

impl LazyBoundarySource {
    fn new(topology: &AsmHistoricalTopology) -> Self {
        Self {
            faces: topology.faces.clone(),
            faces_order: OnceLock::new(),
            face_loops: SortedTable::new(&topology.face_loops),
            loop_coedges: SortedTable::new(&topology.loop_coedges),
            coedges: SortedTable::new(&topology.coedge_topology),
        }
    }

    fn ensure_dense(&self) {
        self.face_loops.ensure_dense();
        self.loop_coedges.ensure_dense();
        self.coedges.ensure_dense();
    }

    fn faces_order(&self) -> Option<&[usize]> {
        self.faces_order
            .get_or_init(|| {
                (!self.faces.in_key_order()).then(|| {
                    let mut order: Vec<usize> = (0..self.faces.len()).collect();
                    order.sort_by_key(|&index| self.faces[index]);
                    order
                })
            })
            .as_deref()
    }

    fn face_rank(&self, face: i64) -> Option<usize> {
        if let Some(order) = self.faces_order() {
            let mut pos = order
                .binary_search_by_key(&face, |&index| self.faces[index])
                .ok()?;
            while pos > 0 && self.faces[order[pos - 1]] == face {
                pos -= 1;
            }
            return Some(pos);
        }
        if let [flat] = self.faces.pages() {
            let mut pos = flat.binary_search(&face).ok()?;
            while pos > 0 && flat[pos - 1] == face {
                pos -= 1;
            }
            return Some(pos);
        }
        let mut pos = self.faces.binary_search(&face).ok()?;
        while pos > 0 && self.faces[pos - 1] == face {
            pos -= 1;
        }
        Some(pos)
    }

    fn compute_edges(&self, face: i64) -> Option<Box<[i64]>> {
        let mut edges = Vec::new();
        let loops = &self.face_loops.sole(face)?.member_refs;
        for &loop_ in loops {
            for &coedge in &self.loop_coedges.sole(loop_)?.member_refs {
                edges.push(self.coedges.sole(coedge)?.edge);
            }
        }
        edges.sort_unstable();
        edges.dedup();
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
                let rank = source.face_rank(face)?;
                let slots = slots.get_or_init(|| {
                    source.ensure_dense();
                    (0..source.faces.len()).map(|_| OnceLock::new()).collect()
                });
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
