// SPDX-License-Identifier: Apache-2.0
//! Index historical loop incidence and point carriers without changing ambiguity gates.
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::history_records::keyed_rows::unique_rows;
use cadmpeg_f3d_native::history_records::{AsmHistoricalRelation, AsmHistoricalTopology};

pub(super) struct LoopIndex<'a> {
    pub(super) face_loops: FastMap<i64, Option<&'a [i64]>>,
    pub(super) loop_coedges: FastMap<i64, Option<&'a [i64]>>,
    pub(super) coedge_edges: FastMap<i64, Option<i64>>,
    pub(super) vertex_points: FastMap<i64, Option<i64>>,
    pub(super) positions: FastMap<i64, Option<cadmpeg_ir::math::Point3>>,
}

impl<'a> LoopIndex<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        let relations =
            |rows: &'a cadmpeg_f3d_native::history_records::SharedVec<AsmHistoricalRelation>| {
                unique_rows(
                    rows.iter()
                        .map(|row| (row.owner_ref, row.member_refs.as_slice())),
                )
            };
        Self {
            face_loops: relations(&topology.face_loops),
            loop_coedges: relations(&topology.loop_coedges),
            coedge_edges: unique_rows(
                topology
                    .coedge_topology
                    .iter()
                    .map(|row| (row.coedge, row.edge)),
            ),
            vertex_points: unique_rows(
                topology
                    .vertex_points
                    .iter()
                    .map(|row| (row.entity, row.carrier)),
            ),
            positions: unique_rows(
                topology
                    .point_positions
                    .iter()
                    .map(|row| (row.point, row.position)),
            ),
        }
    }
}
