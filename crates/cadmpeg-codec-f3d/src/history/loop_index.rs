// SPDX-License-Identifier: Apache-2.0
//! Index historical loop incidence and point carriers without changing ambiguity gates.
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::unique_rows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalPoint, AsmHistoricalRelation,
    AsmHistoricalRow, AsmHistoricalTopology, SharedVec,
};
use std::sync::OnceLock;

struct LazyUniqueRows<'a, T> {
    rows: &'a SharedVec<T>,
    sorted: bool,
    fallback: OnceLock<FastMap<i64, Option<&'a T>>>,
}

impl<'a, T: AsmHistoricalRow> LazyUniqueRows<'a, T> {
    #[inline]
    fn new(rows: &'a SharedVec<T>) -> Self {
        Self {
            rows,
            sorted: rows.in_key_order(),
            fallback: OnceLock::new(),
        }
    }

    #[inline]
    fn sole(&self, key: i64) -> Option<&'a T> {
        if self.sorted {
            if let [flat] = self.rows.pages() {
                let idx = flat
                    .binary_search_by_key(&key, AsmHistoricalRow::key)
                    .ok()?;
                let unique = (idx == 0 || flat[idx - 1].key() != key)
                    && (idx + 1 == flat.len() || flat[idx + 1].key() != key);
                return unique.then(|| &flat[idx]);
            }
            let idx = self
                .rows
                .binary_search_by_key(&key, AsmHistoricalRow::key)
                .ok()?;
            let unique = (idx == 0 || self.rows[idx - 1].key() != key)
                && (idx + 1 == self.rows.len() || self.rows[idx + 1].key() != key);
            return unique.then(|| &self.rows[idx]);
        }
        let map = self
            .fallback
            .get_or_init(|| unique_rows(self.rows.iter().map(|row| (row.key(), row))));
        map.get(&key).copied().flatten()
    }
}

pub(super) struct LoopIndex<'a> {
    face_loops: LazyUniqueRows<'a, AsmHistoricalRelation>,
    loop_coedges: LazyUniqueRows<'a, AsmHistoricalRelation>,
    coedge_edges: LazyUniqueRows<'a, AsmHistoricalCoedge>,
    vertex_points: LazyUniqueRows<'a, AsmHistoricalCarrierBinding>,
    positions: LazyUniqueRows<'a, AsmHistoricalPoint>,
}

impl<'a> LoopIndex<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            face_loops: LazyUniqueRows::new(&topology.face_loops),
            loop_coedges: LazyUniqueRows::new(&topology.loop_coedges),
            coedge_edges: LazyUniqueRows::new(&topology.coedge_topology),
            vertex_points: LazyUniqueRows::new(&topology.vertex_points),
            positions: LazyUniqueRows::new(&topology.point_positions),
        }
    }

    #[inline]
    pub(super) fn face_loops(&self, face: i64) -> Option<&'a [i64]> {
        self.face_loops
            .sole(face)
            .map(|row| row.member_refs.as_slice())
    }

    #[inline]
    pub(super) fn loop_coedges(&self, loop_: i64) -> Option<&'a [i64]> {
        self.loop_coedges
            .sole(loop_)
            .map(|row| row.member_refs.as_slice())
    }

    #[inline]
    pub(super) fn coedge_edge(&self, coedge: i64) -> Option<i64> {
        self.coedge_edges.sole(coedge).map(|row| row.edge)
    }

    #[inline]
    pub(super) fn vertex_point(&self, vertex: i64) -> Option<i64> {
        self.vertex_points.sole(vertex).map(|row| row.carrier)
    }

    #[inline]
    pub(super) fn point_position(&self, point: i64) -> Option<cadmpeg_ir::math::Point3> {
        self.positions.sole(point).map(|row| row.position)
    }
}

#[cfg(test)]
mod tests {
    use super::LoopIndex;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalPoint,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use cadmpeg_ir::math::Point3;

    #[test]
    fn loop_index_sorted_and_unsorted_match_for_unique_missing_and_duplicate_rows() {
        let topology = AsmHistoricalTopology {
            face_loops: vec![
                AsmHistoricalRelation {
                    owner_ref: 1,
                    member_refs: vec![10],
                },
                AsmHistoricalRelation {
                    owner_ref: 2,
                    member_refs: vec![20],
                },
                AsmHistoricalRelation {
                    owner_ref: 2,
                    member_refs: vec![21],
                },
            ]
            .into(),
            loop_coedges: vec![AsmHistoricalRelation {
                owner_ref: 10,
                member_refs: vec![100, 101],
            }]
            .into(),
            coedge_topology: vec![
                AsmHistoricalCoedge {
                    coedge: 100,
                    owner_loop: 10,
                    edge: 50,
                    next: 101,
                    previous: 101,
                    radial_next: 100,
                },
                AsmHistoricalCoedge {
                    coedge: 101,
                    owner_loop: 10,
                    edge: 51,
                    next: 100,
                    previous: 100,
                    radial_next: 101,
                },
            ]
            .into(),
            vertex_points: vec![
                AsmHistoricalCarrierBinding {
                    entity: 200,
                    carrier: 300,
                },
                AsmHistoricalCarrierBinding {
                    entity: 201,
                    carrier: 301,
                },
                AsmHistoricalCarrierBinding {
                    entity: 201,
                    carrier: 302,
                },
            ]
            .into(),
            point_positions: vec![AsmHistoricalPoint {
                point: 300,
                position: Point3::new(1.0, 2.0, 3.0),
            }]
            .into(),
            ..Default::default()
        };
        let sorted = LoopIndex::new(&topology);
        let mut reversed = topology.clone();
        reversed.face_loops.reverse();
        reversed.loop_coedges.reverse();
        reversed.coedge_topology.reverse();
        reversed.vertex_points.reverse();
        reversed.point_positions.reverse();
        let unsorted = LoopIndex::new(&reversed);

        for face in [1, 2, 3] {
            assert_eq!(sorted.face_loops(face), unsorted.face_loops(face));
        }
        assert_eq!(sorted.face_loops(1), Some(&[10][..]));
        assert_eq!(sorted.face_loops(2), None);
        assert_eq!(sorted.face_loops(3), None);

        assert_eq!(sorted.loop_coedges(10), Some(&[100, 101][..]));
        assert_eq!(sorted.loop_coedges(10), unsorted.loop_coedges(10));

        assert_eq!(sorted.coedge_edge(100), Some(50));
        assert_eq!(sorted.coedge_edge(100), unsorted.coedge_edge(100));

        assert_eq!(sorted.vertex_point(200), Some(300));
        assert_eq!(sorted.vertex_point(201), None);
        assert_eq!(sorted.vertex_point(200), unsorted.vertex_point(200));
        assert_eq!(sorted.vertex_point(201), unsorted.vertex_point(201));

        assert_eq!(sorted.point_position(300), Some(Point3::new(1.0, 2.0, 3.0)));
        assert_eq!(sorted.point_position(300), unsorted.point_position(300));
        assert_eq!(sorted.point_position(999), None);
    }
}
