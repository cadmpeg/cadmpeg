// SPDX-License-Identifier: Apache-2.0
//! The bodies of a historical topology and their kinds.

use super::face_points::FaceBoundaries;
use super::keyed_rows::KeyedRows;
use super::{AsmHistoricalRelation, AsmHistoricalTopology};
use cadmpeg_ir::topology::BodyKind;

pub struct HistoricalBodyIndex<'a> {
    pub body_regions: KeyedRows<'a, AsmHistoricalRelation>,
    pub region_shells: KeyedRows<'a, AsmHistoricalRelation>,
    pub shell_faces: KeyedRows<'a, AsmHistoricalRelation>,
    pub shell_wire_edges: KeyedRows<'a, AsmHistoricalRelation>,
    pub shell_free_vertices: KeyedRows<'a, AsmHistoricalRelation>,
    pub boundaries: FaceBoundaries<'a>,
}

impl<'a> HistoricalBodyIndex<'a> {
    pub fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            body_regions: KeyedRows::new(&topology.body_regions),
            region_shells: KeyedRows::new(&topology.region_shells),
            shell_faces: KeyedRows::new(&topology.shell_faces),
            shell_wire_edges: KeyedRows::new(&topology.shell_wire_edges),
            shell_free_vertices: KeyedRows::new(&topology.shell_free_vertices),
            boundaries: FaceBoundaries::new(topology),
        }
    }

    pub fn shells(&self, body: i64) -> impl Iterator<Item = i64> + '_ {
        self.body_regions
            .members(body)
            .unwrap_or_default()
            .iter()
            .flat_map(move |&region| self.region_shells.members(region).unwrap_or_default())
            .copied()
    }

    pub fn is_faceless(&self, body: i64) -> bool {
        let mut shells = self.shells(body).peekable();
        shells.peek().is_some()
            && shells.all(|shell| {
                self.shell_faces
                    .members(shell)
                    .is_none_or(<[i64]>::is_empty)
            })
    }

    pub fn solid_edges(&self, body: i64) -> Option<Vec<i64>> {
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
                .flat_map(|&face| self.boundaries.stated_edges(face))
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

    pub fn is_solid(&self, body: i64) -> bool {
        self.solid_edges(body).is_some()
    }

    pub fn has_complete_solid_topology(&self, body: i64) -> bool {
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
                    let Some(loops) = self.boundaries.face_loops.members(face) else {
                        return false;
                    };
                    if loops.is_empty() {
                        return false;
                    }
                    for &loop_ in loops {
                        let Some(coedges) = self.boundaries.loop_coedges.members(loop_) else {
                            return false;
                        };
                        if coedges.is_empty()
                            || coedges
                                .iter()
                                .any(|&coedge| self.boundaries.coedges.get(coedge).is_none())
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

/// The one kind of the bodies with faces that `after` has and `before` lacks.
pub fn inserted_bodies_kind(
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> Option<BodyKind> {
    let bodies = HistoricalBodyIndex::new(after);
    let mut kinds = after
        .bodies
        .iter()
        .filter(|body| !before.bodies.contains(body) && !bodies.is_faceless(**body))
        .map(|body| {
            bodies.has_complete_solid_topology(*body).then(|| {
                if bodies.is_solid(*body) {
                    BodyKind::Solid
                } else {
                    BodyKind::Sheet
                }
            })
        });
    let kind = kinds.next()??;
    kinds.all(|other| other == Some(kind)).then_some(kind)
}
