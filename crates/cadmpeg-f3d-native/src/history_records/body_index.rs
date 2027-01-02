// SPDX-License-Identifier: Apache-2.0
//! Prove complete body membership and solid topology completeness from one
//! immutable historical topology.

use super::face_points::FaceBoundaries;
use super::fast_map::{FastMap, FastSet};
use super::keyed_rows::{sole_owners, KeyedRows};
use super::{
    AsmHistoricalCarrierBinding, AsmHistoricalCone, AsmHistoricalCylinder, AsmHistoricalEdge,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalPlane, AsmHistoricalRelation,
    AsmHistoricalTopology, PagedSlots, SharedVec,
};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use cadmpeg_core::decode::unique_keys;
use cadmpeg_ir::topology::edge_balance::every_edge_used_evenly;
use cadmpeg_ir::topology::BodyKind;
use std::cell::OnceCell;
use std::collections::HashSet;

fn unique_slot(cell: &OnceCell<HashSet<i64>>, slots: &PagedSlots, slot: i64) -> bool {
    cell.get_or_init(|| unique_keys(slots.into_iter().copied()))
        .contains(&slot)
}

struct LazyRelation<'a> {
    rows: &'a SharedVec<AsmHistoricalRelation>,
    by_owner: KeyedRows<'a, AsmHistoricalRelation>,
    owner_by_member: OnceCell<FastMap<i64, Option<i64>>>,
}

impl<'a> LazyRelation<'a> {
    fn new(rows: &'a SharedVec<AsmHistoricalRelation>) -> Self {
        Self {
            rows,
            by_owner: KeyedRows::new(rows),
            owner_by_member: OnceCell::new(),
        }
    }

    fn members(&self, owner: i64) -> Option<&'a [i64]> {
        self.by_owner.sole(owner).map(|r| r.member_refs.as_slice())
    }

    fn sole_owner(&self, member: i64) -> Option<i64> {
        self.owner_by_member
            .get_or_init(|| sole_owners(self.rows))
            .get(&member)
            .copied()
            .flatten()
    }
}

/// The rows that only the solid tests read.
struct SolidRows<'a> {
    shell_wire_edges: KeyedRows<'a, AsmHistoricalRelation>,
    shell_free_vertices: KeyedRows<'a, AsmHistoricalRelation>,
    boundaries: FaceBoundaries<'a>,
    face_surfaces: KeyedRows<'a, AsmHistoricalCarrierBinding>,
    surface_planes: KeyedRows<'a, AsmHistoricalPlane>,
    surface_cylinders: KeyedRows<'a, AsmHistoricalCylinder>,
    surface_cones: KeyedRows<'a, AsmHistoricalCone>,
    edge_vertices: KeyedRows<'a, AsmHistoricalEdge>,
    edge_curves: KeyedRows<'a, AsmHistoricalOptionalCarrierBinding>,
}

impl SolidRows<'_> {
    /// Whether the edge is one point: it starts and ends at one vertex and has
    /// no curve.
    fn is_point_edge(&self, edge: i64) -> bool {
        (self.edge_vertices.sole(edge)).is_some_and(|row| row.start_vertex == row.end_vertex)
            && (self.edge_curves.sole(edge)).is_some_and(|row| row.carrier.is_none())
    }
}

pub struct CompleteBodyIndex<'a> {
    topology: &'a AsmHistoricalTopology,
    unique_bodies: OnceCell<HashSet<i64>>,
    unique_regions: OnceCell<HashSet<i64>>,
    unique_shells: OnceCell<HashSet<i64>>,
    unique_faces: OnceCell<HashSet<i64>>,
    body_regions: LazyRelation<'a>,
    region_shells: LazyRelation<'a>,
    shell_faces: LazyRelation<'a>,
    solid_rows: OnceCell<SolidRows<'a>>,
}

impl<'a> CompleteBodyIndex<'a> {
    pub fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            topology,
            unique_bodies: OnceCell::new(),
            unique_regions: OnceCell::new(),
            unique_shells: OnceCell::new(),
            unique_faces: OnceCell::new(),
            body_regions: LazyRelation::new(&topology.body_regions),
            region_shells: LazyRelation::new(&topology.region_shells),
            shell_faces: LazyRelation::new(&topology.shell_faces),
            solid_rows: OnceCell::new(),
        }
    }

    fn solid_rows(&self) -> &SolidRows<'a> {
        let topology = self.topology;
        self.solid_rows.get_or_init(|| SolidRows {
            shell_wire_edges: KeyedRows::new(&topology.shell_wire_edges),
            shell_free_vertices: KeyedRows::new(&topology.shell_free_vertices),
            boundaries: FaceBoundaries::new(topology),
            face_surfaces: KeyedRows::new(&topology.face_surfaces),
            surface_planes: KeyedRows::new(&topology.surface_planes),
            surface_cylinders: KeyedRows::new(&topology.surface_cylinders),
            surface_cones: KeyedRows::new(&topology.surface_cones),
            edge_vertices: KeyedRows::new(&topology.edge_vertices),
            edge_curves: KeyedRows::new(&topology.edge_curves),
        })
    }

    fn complete_shells(&self, body: i64) -> Option<Vec<i64>> {
        if !unique_slot(&self.unique_bodies, &self.topology.bodies, body) {
            return None;
        }
        let regions = self.body_regions.members(body)?;
        if regions.is_empty() {
            return None;
        }
        let mut seen_regions = FastSet::default();
        let mut seen_shells = FastSet::default();
        let mut ordered_shells = Vec::new();
        for &region in regions {
            if !seen_regions.insert(region)
                || !unique_slot(&self.unique_regions, &self.topology.regions, region)
                || self.body_regions.sole_owner(region) != Some(body)
            {
                return None;
            }
            let shells = self.region_shells.members(region)?;
            if shells.is_empty() {
                return None;
            }
            for &shell in shells {
                if !seen_shells.insert(shell)
                    || !unique_slot(&self.unique_shells, &self.topology.shells, shell)
                    || self.region_shells.sole_owner(shell) != Some(region)
                {
                    return None;
                }
                ordered_shells.push(shell);
            }
        }
        Some(ordered_shells)
    }

    fn complete_shell_faces(&self, shell: i64, seen_faces: &mut FastSet<i64>) -> Option<&'a [i64]> {
        let faces = self.shell_faces.members(shell)?;
        if faces.is_empty() {
            return None;
        }
        for &face in faces {
            if !seen_faces.insert(face)
                || !unique_slot(&self.unique_faces, &self.topology.faces, face)
                || self.shell_faces.sole_owner(face) != Some(shell)
            {
                return None;
            }
        }
        Some(faces)
    }

    pub fn faces(&self, body: i64) -> Option<Vec<i64>> {
        let shells = self.complete_shells(body)?;
        let mut seen_faces = FastSet::default();
        for shell in shells {
            self.complete_shell_faces(shell, &mut seen_faces)?;
        }
        let mut faces: Vec<_> = seen_faces.into_iter().collect();
        faces.sort_unstable();
        (!faces.is_empty()).then_some(faces)
    }

    pub fn sole_owner_body_faces(&self, body: i64) -> Option<Vec<i64>> {
        let mut faces = Vec::new();
        for &region in self.body_regions.members(body)? {
            if self.body_regions.sole_owner(region) != Some(body) {
                return None;
            }
            for &shell in self.region_shells.members(region)? {
                if self.region_shells.sole_owner(shell) != Some(region) {
                    return None;
                }
                for &face in self.shell_faces.members(shell)? {
                    if self.shell_faces.sole_owner(face) != Some(shell) {
                        return None;
                    }
                    faces.push(face);
                }
            }
        }
        Some(faces)
    }

    pub fn relation_faces(&self, kind: AsmHistoricalEntityKind, local_id: i64) -> Option<Vec<i64>> {
        let mut shells = Vec::new();
        match kind {
            AsmHistoricalEntityKind::Body => {
                for &region in self.body_regions.members(local_id)? {
                    shells.extend_from_slice(self.region_shells.members(region)?);
                }
            }
            AsmHistoricalEntityKind::Region => {
                shells.extend_from_slice(self.region_shells.members(local_id)?);
            }
            AsmHistoricalEntityKind::Shell => shells.push(local_id),
            _ => return None,
        }
        let mut faces = Vec::new();
        for shell in shells {
            faces.extend_from_slice(self.shell_faces.members(shell)?);
        }
        faces.sort_unstable();
        faces.dedup();
        (!faces.is_empty()).then_some(faces)
    }

    pub fn walk_body_faces(&self, mut reach: impl FnMut(i64, i64)) -> Option<()> {
        for &body in &self.topology.bodies {
            reach(body, body);
            for &region in self.body_regions.members(body)? {
                reach(body, region);
                for &shell in self.region_shells.members(region)? {
                    reach(body, shell);
                    for &face in self.shell_faces.members(shell)? {
                        reach(body, face);
                    }
                }
            }
        }
        Some(())
    }

    pub fn is_faceless(&self, body: i64) -> bool {
        let Some(regions) = self.body_regions.members(body) else {
            return false;
        };
        let mut has_shell = false;
        for &region in regions {
            let Some(shells) = self.region_shells.members(region) else {
                return false;
            };
            for &shell in shells {
                has_shell = true;
                if self
                    .shell_faces
                    .members(shell)
                    .is_some_and(|faces| !faces.is_empty())
                {
                    return false;
                }
            }
        }
        has_shell
    }

    fn complete_solid_shells(&self, body: i64) -> Option<Vec<i64>> {
        let occupied = |rows: &KeyedRows<'_, AsmHistoricalRelation>, shell: i64| match rows
            .at_most_one(shell)
        {
            Ok(Some(row)) => !row.member_refs.is_empty(),
            Ok(None) => false,
            Err(_) => true,
        };
        let shells = self.complete_shells(body)?;
        let rows = self.solid_rows();
        let mut seen_faces = FastSet::default();
        for &shell in &shells {
            if occupied(&rows.shell_wire_edges, shell) || occupied(&rows.shell_free_vertices, shell)
            {
                return None;
            }
            for &face in self.complete_shell_faces(shell, &mut seen_faces)? {
                let loops = rows.boundaries.face_loops.sole(face)?;
                if loops.member_refs.is_empty() {
                    let open = rows.face_surfaces.at_most_one(face).ok()?.is_some_and(|b| {
                        let s = b.carrier;
                        rows.surface_planes.get(s).is_some()
                            || rows.surface_cylinders.get(s).is_some()
                            || rows.surface_cones.get(s).is_some()
                    });
                    if open {
                        return None;
                    }
                    continue;
                }
                for &loop_ in &loops.member_refs {
                    let coedges = rows.boundaries.loop_coedges.sole(loop_)?;
                    if coedges.member_refs.is_empty()
                        || coedges
                            .member_refs
                            .iter()
                            .any(|&c| rows.boundaries.coedges.sole(c).is_none())
                    {
                        return None;
                    }
                }
            }
        }
        Some(shells)
    }

    /// A historical coedge states no sense, so an edge closes when its uses can
    /// pair: two faces meet at it, or it is where parts of the shell touch.
    fn shells_are_closed(&self, shells: &[i64]) -> bool {
        let mut seen_faces = FastSet::default();
        for &shell in shells {
            let Some(faces) = self.complete_shell_faces(shell, &mut seen_faces) else {
                return false;
            };
            let mut edges = Vec::new();
            for &face in faces {
                if self
                    .solid_rows()
                    .boundaries
                    .visit_complete_edges(face, |edge| {
                        if !self.solid_rows().is_point_edge(edge) {
                            edges.push(edge);
                        }
                        Some(())
                    })
                    .is_none()
                {
                    return false;
                }
            }
            if !every_edge_used_evenly(edges) {
                return false;
            }
        }
        true
    }

    pub fn complete_solid_kind(&self, body: i64) -> Option<BodyKind> {
        let shells = self.complete_solid_shells(body)?;
        Some(if self.shells_are_closed(&shells) {
            BodyKind::Solid
        } else {
            BodyKind::Sheet
        })
    }
}

/// The one form of the bodies with faces that `after` has and `before` lacks.
pub fn inserted_bodies_kind(
    before: &AsmHistoricalTopology,
    after: &AsmHistoricalTopology,
) -> Option<cadmpeg_ir::design::options::BodyForm> {
    let bodies = CompleteBodyIndex::new(after);
    let kinds = after
        .bodies
        .iter()
        .filter(|body| !before.bodies.contains(body) && !bodies.is_faceless(**body))
        .map(|body| {
            bodies
                .complete_solid_kind(*body)
                .unwrap_or(BodyKind::General)
        });
    cadmpeg_ir::design::options::BodyForm::of_kinds(kinds)
}

#[cfg(test)]
mod tests;
