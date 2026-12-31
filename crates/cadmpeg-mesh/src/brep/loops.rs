// SPDX-License-Identifier: Apache-2.0
//! Face boundary loops.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::geom::{to_u32, to_usize, Slot, NONE};
use super::mesh::{next_in_triangle, Mesh};
use super::regions::Regions;
use super::MeshBrepError;
use cadmpeg_ir::math::array::{cross, dot, sub};

pub(super) struct RegionLoops {
    pub(super) loops: Vec<Vec<u32>>,
    /// Index into `loops` of the outer loop: the only loop that runs
    /// counter-clockwise about the region normal. `None` when there is no such
    /// single loop (the face then lists its loops unclassified).
    pub(super) outer: Option<usize>,
}

impl Loops {
    /// Regions with loops but no unique counter-clockwise loop.
    pub(super) fn ambiguous_regions(&self) -> Vec<usize> {
        self.regions
            .iter()
            .enumerate()
            .filter(|(_, r)| !r.loops.is_empty() && r.outer.is_none())
            .map(|(i, _)| i)
            .collect()
    }
}

pub(super) struct Loops {
    pub(super) regions: Vec<RegionLoops>,
    pub(super) boundary: Vec<bool>,
}

impl Loops {
    /// Splits each loop that passes a vertex twice there, so that a hole that
    /// touches the outline is a loop of its own.
    pub(super) fn split_at_touches(
        &mut self,
        mesh: &Mesh,
        regions: &Regions,
    ) -> Result<(), MeshBrepError> {
        for (region, entry) in regions.list.iter().zip(&mut self.regions) {
            let mut simple = Vec::with_capacity(entry.loops.len());
            for ring in &entry.loops {
                split_ring(mesh, ring, &mut simple)?;
            }
            if simple.len() > entry.loops.len() {
                entry.loops = simple;
                entry.outer = outer(mesh, &entry.loops, region.normal)?;
            }
        }
        Ok(())
    }
}

fn split_ring(mesh: &Mesh, ring: &[u32], simple: &mut Vec<Vec<u32>>) -> Result<(), MeshBrepError> {
    let mut open: Vec<u32> = Vec::with_capacity(ring.len());
    let mut place_of = BTreeMap::new();
    for &he in ring {
        let from = mesh.from(to_usize(he)?)?;
        if let Some(&place) = place_of.get(&from) {
            let closed = open.split_off(place);
            for &he in &closed {
                place_of.remove(&mesh.from(to_usize(he)?)?);
            }
            simple.push(closed);
        }
        place_of.insert(from, open.len());
        open.push(he);
    }
    simple.push(open);
    Ok(())
}

/// The only loop that runs counter-clockwise about `normal`.
fn outer(
    mesh: &Mesh,
    loops: &[Vec<u32>],
    normal: [f64; 3],
) -> Result<Option<usize>, MeshBrepError> {
    let mut positive = None;
    for (index, ring) in loops.iter().enumerate() {
        if signed_area(mesh, ring, normal)? > 0.0 {
            if positive.is_some() {
                return Ok(None);
            }
            positive = Some(index);
        }
    }
    Ok(positive)
}

pub(super) fn trace(mesh: &Mesh, twin: &[u32], regions: &Regions) -> Result<Loops, MeshBrepError> {
    let half_edges = mesh
        .tris
        .len()
        .checked_mul(3)
        .ok_or(MeshBrepError::Internal("half-edge count overflow"))?;
    let mut boundary: Vec<bool> = (0..half_edges).map(|_| false).collect();
    for (he, flag) in boundary.iter_mut().enumerate() {
        let other = *twin.slot(he)?;
        *flag = if other == NONE {
            true
        } else {
            regions.region_of.slot(he / 3)? != regions.region_of.slot(to_usize(other)? / 3)?
        };
    }
    let mut result: Vec<RegionLoops> = regions
        .list
        .iter()
        .map(|_| RegionLoops {
            loops: Vec::new(),
            outer: None,
        })
        .collect();
    let mut visited: Vec<bool> = (0..half_edges).map(|_| false).collect();
    for start in 0..half_edges {
        if *visited.slot(start)? || !*boundary.slot(start)? {
            continue;
        }
        let mut ring = Vec::new();
        let mut current = start;
        loop {
            *visited.slot_mut(current)? = true;
            ring.push(to_u32(current)?);
            current = next_boundary(current, &boundary, twin, half_edges)?;
            if current == start {
                break;
            }
            if *visited.slot(current)? {
                return Err(MeshBrepError::Internal(
                    "boundary walk is not a permutation",
                ));
            }
        }
        let region = to_usize(*regions.region_of.slot(start / 3)?)?;
        result.slot_mut(region)?.loops.push(ring);
    }
    for (index, entry) in result.iter_mut().enumerate() {
        let normal = regions.list.slot(index)?.normal;
        entry.outer = outer(mesh, &entry.loops, normal)?;
    }
    Ok(Loops {
        regions: result,
        boundary,
    })
}

fn next_boundary(
    he: usize,
    boundary: &[bool],
    twin: &[u32],
    limit: usize,
) -> Result<usize, MeshBrepError> {
    let mut current = he;
    for _ in 0..=limit {
        let candidate = next_in_triangle(current)?;
        if *boundary.slot(candidate)? {
            return Ok(candidate);
        }
        let other = *twin.slot(candidate)?;
        if other == NONE {
            return Err(MeshBrepError::Internal("interior half-edge without twin"));
        }
        current = to_usize(other)?;
    }
    Err(MeshBrepError::Internal("triangle fan does not terminate"))
}

/// Area of a loop about `normal`; positive when counter-clockwise.
fn signed_area(mesh: &Mesh, ring: &[u32], normal: [f64; 3]) -> Result<f64, MeshBrepError> {
    let Some(&first) = ring.first() else {
        return Ok(0.0);
    };
    let base = *mesh.pos.slot(to_usize(mesh.from(to_usize(first)?)?)?)?;
    let mut sum = [0.0; 3];
    for &he in ring {
        let he_u = to_usize(he)?;
        let a = sub(*mesh.pos.slot(to_usize(mesh.from(he_u)?)?)?, base);
        let b = sub(*mesh.pos.slot(to_usize(mesh.to(he_u)?)?)?, base);
        let c = cross(a, b);
        sum = [sum[0] + c[0], sum[1] + c[1], sum[2] + c[2]];
    }
    Ok(0.5 * dot(sum, normal))
}
