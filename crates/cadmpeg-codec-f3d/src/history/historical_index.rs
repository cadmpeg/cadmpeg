// SPDX-License-Identifier: Apache-2.0
//! Historical bounds and the historical body index.

use super::topology_rows::KeyedRows;
use crate::history_records::{AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology};

/// The keyed rows that decide the solidity and extent of one state's bodies.
pub(super) struct HistoricalBodyIndex<'a> {
    pub(super) body_regions: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) region_shells: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) shell_faces: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) shell_wire_edges: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) shell_free_vertices: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) face_loops: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) loop_coedges: KeyedRows<'a, AsmHistoricalRelation>,
    pub(super) coedges: KeyedRows<'a, AsmHistoricalCoedge>,
}

impl<'a> HistoricalBodyIndex<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            body_regions: KeyedRows::new(&topology.body_regions),
            region_shells: KeyedRows::new(&topology.region_shells),
            shell_faces: KeyedRows::new(&topology.shell_faces),
            shell_wire_edges: KeyedRows::new(&topology.shell_wire_edges),
            shell_free_vertices: KeyedRows::new(&topology.shell_free_vertices),
            face_loops: KeyedRows::new(&topology.face_loops),
            loop_coedges: KeyedRows::new(&topology.loop_coedges),
            coedges: KeyedRows::new(&topology.coedge_topology),
        }
    }

    pub(super) fn shells(&self, body: i64) -> impl Iterator<Item = i64> + '_ {
        self.body_regions
            .members(body)
            .unwrap_or_default()
            .iter()
            .flat_map(move |&region| self.region_shells.members(region).unwrap_or_default())
            .copied()
    }

    /// Whether `body` has a shell and no face, as a wire body does.
    pub(super) fn is_faceless(&self, body: i64) -> bool {
        let mut shells = self.shells(body).peekable();
        shells.peek().is_some()
            && shells.all(|shell| {
                self.shell_faces
                    .members(shell)
                    .is_none_or(<[i64]>::is_empty)
            })
    }

    /// The edge of each coedge in the loops of `face`, once per coedge.
    pub(super) fn face_edges(&self, face: i64) -> impl Iterator<Item = i64> + '_ {
        self.face_loops
            .members(face)
            .unwrap_or_default()
            .iter()
            .flat_map(move |&loop_| self.loop_coedges.members(loop_).unwrap_or_default())
            .filter_map(move |&coedge| self.coedges.get(coedge))
            .map(|coedge| coedge.edge)
    }

    /// The edges of a solid `body`, or `None` when the body has no shell or
    /// has a shell that is not closed.
    pub(super) fn solid_edges(&self, body: i64) -> Option<Vec<i64>> {
        let mut solid_edges = Vec::new();
        let mut has_shell = false;
        for shell in self.shells(body) {
            let occupied = |rows: &KeyedRows<'_, AsmHistoricalRelation>| {
                rows.members(shell)
                    .is_some_and(|members| !members.is_empty())
            };
            if occupied(&self.shell_wire_edges) || occupied(&self.shell_free_vertices) {
                return None;
            }
            let faces = self.shell_faces.members(shell).unwrap_or_default();
            if faces.is_empty() {
                return None;
            }
            let mut coedge_edges = faces
                .iter()
                .flat_map(|&face| self.face_edges(face))
                .collect::<Vec<_>>();
            coedge_edges.sort_unstable();
            if coedge_edges
                .chunk_by(|left, right| left == right)
                .any(|uses| uses.len() < 2)
            {
                return None;
            }
            coedge_edges.dedup();
            solid_edges.append(&mut coedge_edges);
            has_shell = true;
        }
        has_shell.then_some(solid_edges)
    }

    pub(super) fn is_solid(&self, body: i64) -> bool {
        self.solid_edges(body).is_some()
    }

    pub(super) fn has_complete_solid_topology(&self, body: i64) -> bool {
        let Some(regions) = self.body_regions.members(body) else {
            return false;
        };
        if regions.is_empty() {
            return false;
        }
        for &region in regions {
            let Some(shells) = self.region_shells.members(region) else {
                return false;
            };
            if shells.is_empty() {
                return false;
            }
            for &shell in shells {
                let occupied = |rows: &KeyedRows<'_, AsmHistoricalRelation>| {
                    rows.members(shell)
                        .is_some_and(|members| !members.is_empty())
                };
                if occupied(&self.shell_wire_edges) || occupied(&self.shell_free_vertices) {
                    return false;
                }
                let Some(faces) = self.shell_faces.members(shell) else {
                    return false;
                };
                if faces.is_empty() {
                    return false;
                }
                for &face in faces {
                    let Some(loops) = self.face_loops.members(face) else {
                        return false;
                    };
                    if loops.is_empty() {
                        return false;
                    }
                    for &loop_ in loops {
                        let Some(coedges) = self.loop_coedges.members(loop_) else {
                            return false;
                        };
                        if coedges.is_empty()
                            || coedges
                                .iter()
                                .any(|&coedge| self.coedges.get(coedge).is_none())
                        {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }
}
