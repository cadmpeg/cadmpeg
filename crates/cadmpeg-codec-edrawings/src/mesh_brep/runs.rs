// SPDX-License-Identifier: Apache-2.0
//! Coedge runs: maximal boundary half-edge sequences between kept vertices.

use super::geom::{to_u32, to_usize, Slot, NONE};
use super::loops::Loops;
use super::mesh::Mesh;
use super::MeshBrepError;

/// One coedge: a chain of boundary half-edges of one face loop.
pub(super) struct Run {
    pub(super) start: u32,
    pub(super) end: u32,
    /// The run on the other side of the same edge, or the run itself when the
    /// edge has only one coedge.
    pub(super) partner: u32,
    /// Cleared when the face that owned the run was removed.
    pub(super) live: bool,
}

/// All runs, plus each face loop as a ring of run indices.
pub(super) struct RunSet {
    pub(super) runs: Vec<Run>,
    /// Per region, per loop, the runs in ring order.
    pub(super) rings: Vec<Vec<Vec<u32>>>,
}

/// Split every loop at the kept vertices and pair the runs across edges.
///
/// Returns `None` when the kept set does not give a consistent B-rep: a loop
/// without a kept vertex, a run that starts and ends at one vertex, or two
/// sides of an edge that do not agree on their extent. The caller then
/// retries with every boundary vertex kept, where each run is one half-edge.
pub(super) fn build(
    mesh: &Mesh,
    twin: &[u32],
    loops: &Loops,
    keep: &[bool],
) -> Result<Option<RunSet>, MeshBrepError> {
    let half_edges = mesh.tris.len() * 3;
    let mut run_of: Vec<u32> = (0..half_edges).map(|_| NONE).collect();
    // Flat CSR storage for each run's half-edges avoids one heap allocation per run.
    let mut member_hes: Vec<u32> = Vec::new();
    let mut member_starts: Vec<u32> = Vec::new();
    let mut rings = Vec::with_capacity(loops.regions.len());
    for region in &loops.regions {
        let mut region_rings = Vec::with_capacity(region.loops.len());
        for ring in &region.loops {
            let mut origin = None;
            for (position, &he) in ring.iter().enumerate() {
                if *keep.slot(to_usize(mesh.from(to_usize(he)?)?)?)? {
                    origin = Some(position);
                    break;
                }
            }
            let Some(origin) = origin else {
                return Ok(None);
            };
            let mut ring_runs = Vec::new();
            for offset in 0..ring.len() {
                let he = *ring.slot((origin + offset) % ring.len())?;
                let he_u = to_usize(he)?;
                if *keep.slot(to_usize(mesh.from(he_u)?)?)? {
                    let run_id = to_u32(member_starts.len())?;
                    ring_runs.push(run_id);
                    member_starts.push(to_u32(member_hes.len())?);
                }
                let run_id = to_u32(member_starts.len() - 1)?;
                member_hes.push(he);
                *run_of.slot_mut(he_u)? = run_id;
            }
            region_rings.push(ring_runs);
        }
        rings.push(region_rings);
    }
    let member_end = to_u32(member_hes.len())?;
    let run_count = member_starts.len();
    let mut runs = Vec::with_capacity(run_count);
    for index in 0..run_count {
        let start_off = to_usize(*member_starts.slot(index)?)?;
        let end_off = to_usize(member_starts.get(index + 1).copied().unwrap_or(member_end))?;
        let hes = member_hes
            .get(start_off..end_off)
            .ok_or(MeshBrepError::Internal("run range"))?;
        let first = to_usize(*hes.first().ok_or(MeshBrepError::Internal("empty run"))?)?;
        let last = to_usize(*hes.last().ok_or(MeshBrepError::Internal("empty run"))?)?;
        let (start, end) = (mesh.from(first)?, mesh.to(last)?);
        if start == end {
            return Ok(None);
        }
        let other = *twin.slot(first)?;
        let partner = if other == NONE {
            to_u32(index)?
        } else {
            *run_of.slot(to_usize(other)?)?
        };
        runs.push(Run {
            start,
            end,
            partner,
            live: true,
        });
    }
    for (index, run) in runs.iter().enumerate() {
        let start_off = to_usize(*member_starts.slot(index)?)?;
        let end_off = to_usize(member_starts.get(index + 1).copied().unwrap_or(member_end))?;
        let hes = member_hes
            .get(start_off..end_off)
            .ok_or(MeshBrepError::Internal("run range"))?;
        if run.partner == NONE {
            return Ok(None);
        }
        let partner_u = to_usize(run.partner)?;
        let other = runs.slot(partner_u)?;
        let other_start = to_usize(*member_starts.slot(partner_u)?)?;
        let other_end = to_usize(
            member_starts
                .get(partner_u + 1)
                .copied()
                .unwrap_or(member_end),
        )?;
        if to_usize(other.partner)? != index {
            return Ok(None);
        }
        if partner_u == index {
            if hes.iter().any(|&he| {
                usize::try_from(he)
                    .ok()
                    .and_then(|h| twin.get(h))
                    .is_some_and(|&t| t != NONE)
            }) {
                return Ok(None);
            }
            continue;
        }
        if other.start != run.end || other.end != run.start || hes.len() != other_end - other_start
        {
            return Ok(None);
        }
        for &he in hes {
            let opposite = *twin.slot(to_usize(he)?)?;
            if opposite == NONE {
                return Ok(None);
            }
            if *run_of.slot(to_usize(opposite)?)? != run.partner {
                return Ok(None);
            }
        }
    }
    Ok(Some(RunSet { runs, rings }))
}

impl RunSet {
    /// Remove every face whose only loop has two runs and join the faces on
    /// both sides of it.
    ///
    /// Such a face has no area: its two coedges run between the same two
    /// vertices in opposite directions, so the face is a sliver that the
    /// collinear merge reduced to a digon. The coedge across each of its two
    /// edges becomes the partner of the other one, which makes the neighbours
    /// share one edge. A coedge whose partner was the digon's own other coedge
    /// disappears with the face; a coedge that had no partner stays unpaired.
    /// Returns the number of faces removed.
    pub(super) fn collapse_digons(&mut self) -> Result<usize, MeshBrepError> {
        let mut collapsed = 0;
        for region in 0..self.rings.len() {
            let [ring] = self.rings.slot(region)?.as_slice() else {
                continue;
            };
            let &[first, second] = ring.as_slice() else {
                continue;
            };
            let first_u = to_usize(first)?;
            let second_u = to_usize(second)?;
            let across_first = self.runs.slot(first_u)?.partner;
            let across_second = self.runs.slot(second_u)?.partner;
            self.runs.slot_mut(first_u)?.live = false;
            self.runs.slot_mut(second_u)?.live = false;
            self.rings.slot_mut(region)?.clear();
            collapsed += 1;
            let outside = |run: u32| run != first && run != second;
            match (outside(across_first), outside(across_second)) {
                (true, true) => {
                    self.runs.slot_mut(to_usize(across_first)?)?.partner = across_second;
                    self.runs.slot_mut(to_usize(across_second)?)?.partner = across_first;
                }
                (true, false) => {
                    self.runs.slot_mut(to_usize(across_first)?)?.partner = across_first;
                }
                (false, true) => {
                    self.runs.slot_mut(to_usize(across_second)?)?.partner = across_second;
                }
                (false, false) => {}
            }
        }
        Ok(collapsed)
    }

    /// Whether any closed shell has fewer than four faces (and therefore
    /// cannot enclose a solid volume).
    pub(super) fn has_flat_closed_shell(
        &self,
        component_of_region: &[u32],
    ) -> Result<bool, MeshBrepError> {
        let mut components = 0_usize;
        for &c in component_of_region {
            if c == NONE {
                continue;
            }
            let next = to_usize(c)?
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("component count overflow"))?;
            components = components.max(next);
        }
        let mut faces: Vec<usize> = (0..components).map(|_| 0).collect();
        let mut open: Vec<bool> = (0..components).map(|_| false).collect();
        for (region, region_rings) in self.rings.iter().enumerate() {
            if region_rings.is_empty() {
                continue;
            }
            let c_u32 = *component_of_region.slot(region)?;
            if c_u32 == NONE {
                continue;
            }
            let component = to_usize(c_u32)?;
            *faces.slot_mut(component)? += 1;
            for &run in region_rings.iter().flatten() {
                if self.runs.slot(to_usize(run)?)?.partner == run {
                    *open.slot_mut(component)? = true;
                }
            }
        }
        Ok(faces
            .iter()
            .zip(&open)
            .any(|(&count, &is_open)| count > 0 && count < 4 && !is_open))
    }
}
