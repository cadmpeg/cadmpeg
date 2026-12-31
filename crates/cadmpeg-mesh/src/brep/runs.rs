// SPDX-License-Identifier: Apache-2.0
//! Coedge runs: maximal boundary half-edge sequences between kept vertices.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::edges::{fit, near, EdgeCurve};
use super::geom::{to_u32, to_usize, Slot, NONE};
use super::loops::Loops;
use super::mesh::Mesh;
use super::regions::Regions;
use super::MeshBrepError;

pub(super) struct Run {
    pub(super) start: u32,
    pub(super) end: u32,
    pub(super) partner: u32,
    pub(super) live: bool,
    /// The half-edges, where a curved face is on a side.
    pub(super) along_curved: Vec<u32>,
    pub(super) curve: EdgeCurve,
    /// Greatest distance of the curve from the faces, where it lies on no
    /// curve of both.
    pub(super) tolerance: Option<f64>,
}

pub(super) struct RunSet {
    pub(super) runs: Vec<Run>,
    pub(super) rings: Vec<Vec<Vec<u32>>>,
}

pub(super) fn build(
    mesh: &Mesh,
    twin: &[u32],
    loops: &Loops,
    keep: &[bool],
    regions: &Regions,
) -> Result<Option<RunSet>, MeshBrepError> {
    let half_edges = mesh
        .tris
        .len()
        .checked_mul(3)
        .ok_or(MeshBrepError::Internal("half-edge count overflow"))?;
    let mut run_of: Vec<u32> = (0..half_edges).map(|_| NONE).collect();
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
                let idx = origin
                    .checked_add(offset)
                    .and_then(|sum| sum.checked_rem(ring.len()))
                    .ok_or(MeshBrepError::Internal("ring index overflow"))?;
                let he = *ring.slot(idx)?;
                let he_u = to_usize(he)?;
                if *keep.slot(to_usize(mesh.from(he_u)?)?)? {
                    let run_id = to_u32(member_starts.len())?;
                    ring_runs.push(run_id);
                    member_starts.push(to_u32(member_hes.len())?);
                }
                let run_id = to_u32(
                    member_starts
                        .len()
                        .checked_sub(1)
                        .ok_or(MeshBrepError::Internal("empty run starts"))?,
                )?;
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
        let next_idx = index
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("run index overflow"))?;
        let end_off = to_usize(member_starts.get(next_idx).copied().unwrap_or(member_end))?;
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
            along_curved: if regions.beside_curved(first, twin)? {
                hes.to_vec()
            } else {
                Vec::new()
            },
            curve: EdgeCurve::Line,
            tolerance: None,
        });
    }
    for (index, run) in runs.iter().enumerate() {
        let start_off = to_usize(*member_starts.slot(index)?)?;
        let next_idx = index
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("run index overflow"))?;
        let end_off = to_usize(member_starts.get(next_idx).copied().unwrap_or(member_end))?;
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
            partner_u
                .checked_add(1)
                .and_then(|next| member_starts.get(next))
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
        let Some(other_len) = other_end.checked_sub(other_start) else {
            return Ok(None);
        };
        if other.start != run.end || other.end != run.start || hes.len() != other_len {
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
    /// Gives each edge of a curved face its curve. Returns the curved regions
    /// that have an edge without one.
    pub(super) fn fit_curves(
        &mut self,
        mesh: &Mesh,
        twin: &[u32],
        regions: &Regions,
    ) -> Result<Vec<u32>, MeshBrepError> {
        let mut refused = Vec::new();
        let mut size = vec![0_usize; regions.list.len()];
        for &region in &regions.region_of {
            let count = size.slot_mut(to_usize(region)?)?;
            *count = count
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("region size overflow"))?;
        }
        for (index, run) in self.runs.iter_mut().enumerate() {
            let Some(&first) = run.along_curved.first() else {
                continue;
            };
            if to_usize(run.partner)? < index {
                continue;
            }
            let first = to_usize(first)?;
            let mut chain = vec![*mesh.pos.slot(to_usize(run.start)?)?];
            for &he in &run.along_curved {
                chain.push(*mesh.pos.slot(to_usize(mesh.to(to_usize(he)?)?)?)?);
            }
            let here = *regions.region_of.slot(first / 3)?;
            let there = match *twin.slot(first)? {
                NONE => here,
                other => *regions.region_of.slot(to_usize(other)? / 3)?,
            };
            let shapes = [
                regions.list.slot(to_usize(here)?)?.carrier(),
                regions.list.slot(to_usize(there)?)?.carrier(),
            ];
            if let Some(curve) = fit(&chain, [&shapes[0], &shapes[1]]) {
                run.curve = curve;
                continue;
            }
            if let Some((curve, tolerance)) = near(&chain, [&shapes[0], &shapes[1]]) {
                run.curve = curve;
                run.tolerance = Some(tolerance);
                continue;
            }
            let mut sides = [here, there];
            sides.sort_by_key(|&side| {
                usize::try_from(side)
                    .ok()
                    .and_then(|side| size.get(side).copied())
            });
            refused.extend(sides.into_iter().find(|&side| regions.curved(side)));
        }
        refused.sort_unstable();
        refused.dedup();
        Ok(refused)
    }

    pub(super) fn collapse_digons(&mut self) -> Result<usize, MeshBrepError> {
        let mut collapsed = 0_usize;
        for region in 0..self.rings.len() {
            let [ring] = self.rings.slot(region)?.as_slice() else {
                continue;
            };
            let &[first, second] = ring.as_slice() else {
                continue;
            };
            let first_u = to_usize(first)?;
            let second_u = to_usize(second)?;
            if !self.runs.slot(first_u)?.along_curved.is_empty()
                || !self.runs.slot(second_u)?.along_curved.is_empty()
            {
                continue;
            }
            let across_first = self.runs.slot(first_u)?.partner;
            let across_second = self.runs.slot(second_u)?.partner;
            self.runs.slot_mut(first_u)?.live = false;
            self.runs.slot_mut(second_u)?.live = false;
            self.rings.slot_mut(region)?.clear();
            collapsed = collapsed
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("collapsed digon count overflow"))?;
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

    /// For each component, whether it is closed and has fewer than four faces.
    pub(super) fn flat_closed_shells(
        &self,
        component_of_region: &[u32],
        components: usize,
    ) -> Result<Vec<bool>, MeshBrepError> {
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
            let count = faces.slot_mut(component)?;
            *count = count
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("face count overflow"))?;
            for &run in region_rings.iter().flatten() {
                if self.runs.slot(to_usize(run)?)?.partner == run {
                    *open.slot_mut(component)? = true;
                }
            }
        }
        Ok(faces
            .iter()
            .zip(&open)
            .map(|(&count, &is_open)| count > 0 && count < 4 && !is_open)
            .collect())
    }
}
