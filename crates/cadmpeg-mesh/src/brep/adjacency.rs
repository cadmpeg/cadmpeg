// SPDX-License-Identifier: Apache-2.0
//! Half-edge pairing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::geom::{corner, to_u32, to_usize, Slot, NONE};
use super::mesh::Mesh;
use super::{MeshBrepError, MIN_WEDGE_ANGLE_RAD};
use cadmpeg_ir::math::array::{dot, norm, sub};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;

pub(super) struct Adjacency {
    pub(super) twin: Vec<u32>,
    pub(super) open_he: Vec<u32>,
    pub(super) open_edges: usize,
    pub(super) non_manifold_edges: usize,
}

fn next_corner(k: usize) -> usize {
    match k {
        0 => 1,
        1 => 2,
        _ => 0,
    }
}

fn prev_corner(k: usize) -> usize {
    match k {
        0 => 2,
        1 => 0,
        _ => 1,
    }
}

fn next_cyclic(index: usize, len: usize) -> Result<usize, MeshBrepError> {
    index
        .checked_add(1)
        .and_then(|next| next.checked_rem(len))
        .ok_or(MeshBrepError::Internal("cyclic index overflow"))
}

pub(super) fn build(tris: &[[u32; 3]]) -> Result<Adjacency, MeshBrepError> {
    let half_edges = tris
        .len()
        .checked_mul(3)
        .ok_or(MeshBrepError::Internal("half-edge count overflow"))?;
    to_u32(half_edges)?;
    let from = |he: usize| corner(tris.slot(he / 3)?, he % 3);
    let to = |he: usize| corner(tris.slot(he / 3)?, next_corner(he % 3));
    let mut max_lo = 0_usize;
    for tri in tris {
        for k in 0..3 {
            let (a, b) = (corner(tri, k)?, corner(tri, next_corner(k))?);
            max_lo = max_lo.max(to_usize(a.min(b))?);
        }
    }
    let buckets = max_lo
        .checked_add(1)
        .ok_or(MeshBrepError::Internal("vertex bucket overflow"))?;
    let mut counts: Vec<u32> = (0..buckets).map(|_| 0).collect();
    for he in 0..half_edges {
        let lo = to_usize(from(he)?.min(to(he)?))?;
        let slot = counts.slot_mut(lo)?;
        *slot = slot
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("bucket count overflow"))?;
    }
    let mut total = 0_u32;
    for slot in &mut counts {
        let count = *slot;
        *slot = total;
        total = total
            .checked_add(count)
            .ok_or(MeshBrepError::Internal("bucket offset overflow"))?;
    }
    let mut entries: Vec<(u32, u32)> = (0..half_edges).map(|_| (0, 0)).collect();
    for he in 0..half_edges {
        let (a, b) = (from(he)?, to(he)?);
        let (lo, hi) = (to_usize(a.min(b))?, a.max(b));
        let pos = counts.slot_mut(lo)?;
        *entries.slot_mut(to_usize(*pos)?)? = (hi, to_u32(he)?);
        *pos = pos
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("bucket cursor overflow"))?;
    }
    let mut adjacency = Adjacency {
        twin: (0..half_edges).map(|_| NONE).collect(),
        open_he: Vec::new(),
        open_edges: 0,
        non_manifold_edges: 0,
    };
    let mut start = 0_usize;
    for &end_u32 in &counts {
        let end = to_usize(end_u32)?;
        if start == end {
            continue;
        }
        let slice = entries
            .get_mut(start..end)
            .ok_or(MeshBrepError::Internal("bucket slice"))?;
        if slice.len() > 1 {
            slice.sort_unstable();
        }
        let mut cursor = 0;
        while cursor < slice.len() {
            let hi = slice.slot(cursor)?.0;
            let mut group_end = cursor
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("group cursor overflow"))?;
            while slice.get(group_end).is_some_and(|&(h, _)| h == hi) {
                group_end = group_end
                    .checked_add(1)
                    .ok_or(MeshBrepError::Internal("group cursor overflow"))?;
            }
            let group = slice
                .get(cursor..group_end)
                .ok_or(MeshBrepError::Internal("edge group"))?;
            match group {
                [(_, he)] => {
                    adjacency.open_edges = adjacency
                        .open_edges
                        .checked_add(1)
                        .ok_or(MeshBrepError::Internal("open edge count overflow"))?;
                    adjacency.open_he.push(*he);
                }
                [(_, first), (_, second)] => {
                    let (first_u, second_u) = (to_usize(*first)?, to_usize(*second)?);
                    if from(first_u)? == to(second_u)? {
                        *adjacency.twin.slot_mut(first_u)? = *second;
                        *adjacency.twin.slot_mut(second_u)? = *first;
                    } else {
                        adjacency.non_manifold_edges = adjacency
                            .non_manifold_edges
                            .checked_add(1)
                            .ok_or(MeshBrepError::Internal("non-manifold count overflow"))?;
                    }
                }
                _ => {
                    adjacency.non_manifold_edges = adjacency
                        .non_manifold_edges
                        .checked_add(1)
                        .ok_or(MeshBrepError::Internal("non-manifold count overflow"))?;
                }
            }
            cursor = group_end;
        }
        start = end;
    }
    Ok(adjacency)
}

pub(super) fn pair_around_edges(
    mesh: &Mesh,
    twin: &mut [u32],
    non_manifold_edges: &mut usize,
    allow_coincident: bool,
) -> Result<usize, MeshBrepError> {
    let mut entries: Vec<(u32, u32, u32)> = Vec::new();
    for (he, &other) in twin.iter().enumerate() {
        if other == NONE {
            let (a, b) = (mesh.from(he)?, mesh.to(he)?);
            entries.push((a.min(b), a.max(b), to_u32(he)?));
        }
    }
    entries.sort_unstable();
    let mut paired = 0_usize;
    let mut start = 0_usize;
    while start < entries.len() {
        let key = entries.get(start).map(|&(lo, hi, _)| (lo, hi));
        let mut end = start
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("edge cursor overflow"))?;
        while entries.get(end).map(|&(lo, hi, _)| (lo, hi)) == key {
            end = end
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("edge cursor overflow"))?;
        }
        let group = entries
            .get(start..end)
            .ok_or(MeshBrepError::Internal("edge group"))?;
        start = end;
        let Some((lo, hi)) = key else {
            continue;
        };
        if group.len() < 4 || group.len() % 2 != 0 {
            continue;
        }
        let Some(order) = angular_order(mesh, lo, hi, group, allow_coincident)? else {
            continue;
        };
        for (i, &(he, forward)) in order.iter().enumerate() {
            let (next, next_forward) = *order
                .get(next_cyclic(i, order.len())?)
                .ok_or(MeshBrepError::Internal("angular order"))?;
            if !forward && next_forward {
                *twin.slot_mut(to_usize(he)?)? = next;
                *twin.slot_mut(to_usize(next)?)? = he;
            }
        }
        *non_manifold_edges = non_manifold_edges
            .checked_sub(1)
            .ok_or(MeshBrepError::Internal("non-manifold count"))?;
        paired = paired
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("paired edge count overflow"))?;
    }
    Ok(paired)
}

fn angular_order(
    mesh: &Mesh,
    lo: u32,
    hi: u32,
    group: &[(u32, u32, u32)],
    allow_coincident: bool,
) -> Result<Option<Vec<(u32, bool)>>, MeshBrepError> {
    let (p_lo, p_hi) = (
        *mesh.pos.slot(to_usize(lo)?)?,
        *mesh.pos.slot(to_usize(hi)?)?,
    );
    let axis = sub(p_hi, p_lo);
    let Some(d_unit) = UnitVector3::normalized(Vector3::from(axis)) else {
        return Ok(None);
    };
    let d: [f64; 3] = (*d_unit.as_raw()).into();
    let [e1, e2]: [[f64; 3]; 2] = d_unit.derived_basis().map(|v| (*v.as_raw()).into());
    let mut items: Vec<(f64, u32, bool)> = Vec::with_capacity(group.len());
    let mut forward_count = 0_usize;
    for &(_, _, he) in group {
        let he_u = to_usize(he)?;
        let forward = mesh.from(he_u)? == lo;
        if forward {
            forward_count = forward_count
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("forward edge count overflow"))?;
        }
        let tri = mesh.tris.slot(he_u / 3)?;
        let apex = *mesh
            .pos
            .slot(to_usize(corner(tri, prev_corner(he_u % 3))?)?)?;
        let mut n = sub(apex, p_lo);
        let along = dot(n, d);
        n = [
            n[0] - along * d[0],
            n[1] - along * d[1],
            n[2] - along * d[2],
        ];
        if norm(n) <= 0.0 {
            return Ok(None);
        }
        items.push((dot(n, e2).atan2(dot(n, e1)), he, forward));
    }
    if forward_count.checked_mul(2) != Some(group.len()) {
        return Ok(None);
    }
    items.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut ordered = items;
    if !allow_coincident {
        for (i, item) in ordered.iter().enumerate() {
            let next_i = next_cyclic(i, ordered.len())?;
            let next = ordered
                .get(next_i)
                .ok_or(MeshBrepError::Internal("angular order"))?;
            let gap = if next_i == 0 {
                next.0 - item.0 + std::f64::consts::TAU
            } else {
                next.0 - item.0
            };
            if gap < MIN_WEDGE_ANGLE_RAD || item.2 == next.2 {
                return Ok(None);
            }
        }
        return Ok(Some(
            ordered.into_iter().map(|(_, he, f)| (he, f)).collect(),
        ));
    }
    if !ordered_alternates(&ordered) {
        let n = ordered.len();
        for start_i in 0..n {
            let next_i = next_cyclic(start_i, n)?;
            let prev_i = if start_i == 0 {
                n.checked_sub(1)
            } else {
                start_i.checked_sub(1)
            }
            .ok_or(MeshBrepError::Internal("angular order index"))?;
            let (Some(a), Some(b), Some(prev)) = (
                ordered.get(start_i).copied(),
                ordered.get(next_i).copied(),
                ordered.get(prev_i).copied(),
            ) else {
                continue;
            };
            let gap = if next_i == 0 {
                b.0 - a.0 + std::f64::consts::TAU
            } else {
                b.0 - a.0
            };
            if gap.abs() < MIN_WEDGE_ANGLE_RAD && a.2 != b.2 && prev.2 == a.2 {
                ordered.swap(start_i, next_i);
            }
        }
    }
    if !ordered_alternates(&ordered) {
        return Ok(None);
    }
    Ok(Some(
        ordered.into_iter().map(|(_, he, f)| (he, f)).collect(),
    ))
}

fn ordered_alternates(items: &[(f64, u32, bool)]) -> bool {
    items.iter().enumerate().all(|(i, item)| {
        i.checked_add(1)
            .and_then(|next| next.checked_rem(items.len()))
            .and_then(|next| items.get(next))
            .is_some_and(|next| item.2 != next.2)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn angular_order_handles_large_finite_and_overflowing_edge_vectors() {
        let large_mesh = Mesh {
            pos: vec![
                [0.0, 0.0, 0.0],
                [1.0e200, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
            ],
            tris: vec![[0, 1, 2], [0, 1, 3], [1, 0, 4], [1, 0, 5]],
            groups: Vec::new(),
            normal: Vec::new(),
            area: Vec::new(),
            min_cos: Vec::new(),
            dropped: 0,
            signed_volume: 0.0,
            tolerance: 0.001,
        };
        let group = [(0, 1, 0), (0, 1, 3), (0, 1, 6), (0, 1, 9)];
        let ordered = angular_order(&large_mesh, 0, 1, &group, false)
            .expect("no error")
            .expect("large finite edge must produce alternating angular order");
        assert_eq!(ordered.len(), 4);

        let overflow_mesh = Mesh {
            pos: vec![
                [-1.0e308, 0.0, 0.0],
                [1.0e308, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, -1.0, 0.0],
                [0.0, 0.0, 1.0],
                [0.0, 0.0, -1.0],
            ],
            tris: vec![[0, 1, 2], [0, 1, 3], [1, 0, 4], [1, 0, 5]],
            groups: Vec::new(),
            normal: Vec::new(),
            area: Vec::new(),
            min_cos: Vec::new(),
            dropped: 0,
            signed_volume: 0.0,
            tolerance: 0.001,
        };
        assert!(angular_order(&overflow_mesh, 0, 1, &group, false)
            .expect("no error")
            .is_none());
    }
}
