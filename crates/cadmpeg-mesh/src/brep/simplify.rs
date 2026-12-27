// SPDX-License-Identifier: Apache-2.0
//! Choice of the vertices that survive as B-rep vertices.

use cadmpeg_ir::math::array::segment_distance;

use super::geom::{to_usize, Slot, NONE};
use super::loops::Loops;
use super::mesh::Mesh;
use super::regions::Regions;
use super::{MeshBrepError, COLLINEAR_TOLERANCE_MM};

pub(super) fn boundary_vertices(mesh: &Mesh, loops: &Loops) -> Result<Vec<bool>, MeshBrepError> {
    let mut on_boundary = vec![false; mesh.pos.len()];
    for (he, &flag) in loops.boundary.iter().enumerate() {
        if flag {
            *on_boundary.slot_mut(to_usize(mesh.from(he)?)?)? = true;
        }
    }
    Ok(on_boundary)
}

pub(super) fn select_kept(
    mesh: &Mesh,
    twin: &[u32],
    loops: &Loops,
    on_boundary: &[bool],
    regions: &Regions,
    pinned: &[u32],
) -> Result<Vec<bool>, MeshBrepError> {
    let vertex_count = mesh.pos.len();
    let mut degree: Vec<u32> = (0..vertex_count).map(|_| 0).collect();
    for (he, &flag) in loops.boundary.iter().enumerate() {
        if !flag {
            continue;
        }
        let other = *twin.slot(he)?;
        let counted = if other == NONE {
            true
        } else {
            he < to_usize(other)?
        };
        if counted {
            *degree.slot_mut(to_usize(mesh.from(he)?)?)? += 1;
            *degree.slot_mut(to_usize(mesh.to(he)?)?)? += 1;
        }
    }
    let mut keep = Vec::with_capacity(vertex_count);
    for (&on, &deg) in on_boundary.iter().zip(&degree) {
        keep.push(on && deg != 2);
    }
    drop(degree);
    for &vertex in pinned {
        let vertex = to_usize(vertex)?;
        if *on_boundary.slot(vertex)? {
            *keep.slot_mut(vertex)? = true;
        }
    }
    pin_curved_rings(mesh, twin, loops, regions, &mut keep)?;
    let mut decided: Vec<bool> = (0..vertex_count).map(|_| false).collect();
    let mut verts: Vec<u32> = Vec::new();
    let mut curved: Vec<bool> = Vec::new();
    let mut chain: Vec<u32> = Vec::new();
    let mut stack: Vec<(usize, usize)> = Vec::new();
    for region in &loops.regions {
        for ring in &region.loops {
            curved.clear();
            for &he in ring {
                curved.push(regions.beside_curved(to_usize(he)?, twin)?);
            }
            verts.clear();
            verts.reserve(ring.len());
            for &he in ring {
                verts.push(mesh.from(to_usize(he)?)?);
            }
            simplify_ring(
                mesh,
                &verts,
                &curved,
                &mut keep,
                &mut decided,
                &mut chain,
                &mut stack,
            )?;
        }
    }
    Ok(keep)
}

/// Gives each closed boundary of a curved face two vertices, because an edge
/// has two different ends.
fn pin_curved_rings(
    mesh: &Mesh,
    twin: &[u32],
    loops: &Loops,
    regions: &Regions,
    keep: &mut [bool],
) -> Result<(), MeshBrepError> {
    for ring in loops.regions.iter().flat_map(|region| &region.loops) {
        let mut kept = Vec::new();
        let mut curved = true;
        for (position, &he) in ring.iter().enumerate() {
            let he = to_usize(he)?;
            curved &= regions.beside_curved(he, twin)?;
            if *keep.slot(to_usize(mesh.from(he)?)?)? {
                kept.push(position);
            }
        }
        if !curved || kept.len() > 1 {
            continue;
        }
        let first = kept.first().copied().unwrap_or(0);
        for position in [first, (first + ring.len() / 2) % ring.len()] {
            let he = to_usize(*ring.slot(position)?)?;
            *keep.slot_mut(to_usize(mesh.from(he)?)?)? = true;
        }
    }
    Ok(())
}

fn simplify_ring(
    mesh: &Mesh,
    verts: &[u32],
    curved: &[bool],
    keep: &mut [bool],
    decided: &mut [bool],
    chain: &mut Vec<u32>,
    stack: &mut Vec<(usize, usize)>,
) -> Result<(), MeshBrepError> {
    let len = verts.len();
    let mut anchor = None;
    for (position, &vertex) in verts.iter().enumerate() {
        if *keep.slot(to_usize(vertex)?)? {
            anchor = Some(position);
            break;
        }
    }
    let first = match anchor {
        Some(position) => position,
        None => {
            let vertex = *verts.first().ok_or(MeshBrepError::Internal("empty loop"))?;
            *keep.slot_mut(to_usize(vertex)?)? = true;
            0
        }
    };
    let mut walked = 0;
    let mut at = first;
    while walked < len {
        chain.clear();
        chain.push(*verts.slot(at)?);
        let mut next = (at + 1) % len;
        loop {
            let vertex = *verts.slot(next)?;
            chain.push(vertex);
            if *keep.slot(to_usize(vertex)?)? || chain.len() > len + 1 {
                break;
            }
            next = (next + 1) % len;
        }
        walked += chain.len() - 1;
        let follows_curve = *curved.slot(at)?;
        at = next;
        let interior = chain
            .get(1..chain.len() - 1)
            .ok_or(MeshBrepError::Internal("chain interior"))?;
        let Some(&probe) = interior.first() else {
            continue;
        };
        if *decided.slot(to_usize(probe)?)? {
            continue;
        }
        for &vertex in interior {
            *decided.slot_mut(to_usize(vertex)?)? = true;
        }
        if !follows_curve {
            douglas_peucker(mesh, chain, keep, stack)?;
        }
    }
    Ok(())
}

pub(super) fn douglas_peucker(
    mesh: &Mesh,
    chain: &[u32],
    keep: &mut [bool],
    stack: &mut Vec<(usize, usize)>,
) -> Result<(), MeshBrepError> {
    let mut budget = chain
        .len()
        .checked_mul(64)
        .ok_or(MeshBrepError::Internal("simplify budget overflow"))?;
    stack.clear();
    stack.push((0_usize, chain.len() - 1));
    while let Some((low, high)) = stack.pop() {
        if high <= low + 1 {
            continue;
        }
        let interior = high - (low + 1);
        if interior > budget {
            for index in low + 1..high {
                *keep.slot_mut(to_usize(*chain.slot(index)?)?)? = true;
            }
            continue;
        }
        budget -= interior;
        let a = *mesh.pos.slot(to_usize(*chain.slot(low)?)?)?;
        let b = *mesh.pos.slot(to_usize(*chain.slot(high)?)?)?;
        let mut worst = None;
        let mut worst_distance = COLLINEAR_TOLERANCE_MM;
        for index in low + 1..high {
            let p = *mesh.pos.slot(to_usize(*chain.slot(index)?)?)?;
            let distance = segment_distance(p, a, b);
            if distance > worst_distance {
                worst_distance = distance;
                worst = Some(index);
            }
        }
        if let Some(index) = worst {
            *keep.slot_mut(to_usize(*chain.slot(index)?)?)? = true;
            stack.push((low, index));
            stack.push((index, high));
        }
    }
    Ok(())
}
