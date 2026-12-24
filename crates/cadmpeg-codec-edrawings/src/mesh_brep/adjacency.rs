// SPDX-License-Identifier: Apache-2.0
//! Half-edge pairing.

use super::geom::{corner, dot, norm, sub, to_u32, to_usize, Slot, NONE};
use super::mesh::Mesh;
use super::{MeshBrepError, MIN_WEDGE_ANGLE_RAD};
use cadmpeg_ir::math::array::cross;

/// Twin table and edge statistics.
pub(super) struct Adjacency {
    /// Opposite half-edge of a manifold, oppositely oriented pair, or [`NONE`].
    pub(super) twin: Vec<u32>,
    /// Half-edges whose undirected edge is used by exactly one triangle.
    pub(super) open_he: Vec<u32>,
    /// Undirected edges used by exactly one triangle.
    pub(super) open_edges: usize,
    /// Undirected edges used by more than two triangles or by a pair with
    /// equal direction. Their half-edges stay unpaired.
    pub(super) non_manifold_edges: usize,
}

/// Pair the half-edges of `tris`; half-edge `3 * t + k` runs from corner `k`
/// of triangle `t` to corner `(k + 1) % 3`.
pub(super) fn build(tris: &[[u32; 3]]) -> Result<Adjacency, MeshBrepError> {
    let half_edges = tris
        .len()
        .checked_mul(3)
        .ok_or(MeshBrepError::Internal("half-edge count overflow"))?;
    to_u32(half_edges)?;
    let from = |he: usize| corner(tris.slot(he / 3)?, he % 3);
    let to = |he: usize| corner(tris.slot(he / 3)?, (he % 3 + 1) % 3);
    let mut max_lo = 0_usize;
    for tri in tris {
        for k in 0..3 {
            let (a, b) = (corner(tri, k)?, corner(tri, (k + 1) % 3)?);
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
    // Convert counts to starting offsets in place; after scattering, `write_at[lo]`
    // holds the end offset of bucket `lo`.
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
        *pos += 1;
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
            let mut group_end = cursor + 1;
            while slice.get(group_end).is_some_and(|&(h, _)| h == hi) {
                group_end += 1;
            }
            let group = slice
                .get(cursor..group_end)
                .ok_or(MeshBrepError::Internal("edge group"))?;
            match group {
                [(_, he)] => {
                    adjacency.open_edges += 1;
                    adjacency.open_he.push(*he);
                }
                [(_, first), (_, second)] => {
                    let (first_u, second_u) = (to_usize(*first)?, to_usize(*second)?);
                    if from(first_u)? == to(second_u)? {
                        *adjacency.twin.slot_mut(first_u)? = *second;
                        *adjacency.twin.slot_mut(second_u)? = *first;
                    } else {
                        adjacency.non_manifold_edges += 1;
                    }
                }
                _ => adjacency.non_manifold_edges += 1,
            }
            cursor = group_end;
        }
        start = end;
    }
    Ok(adjacency)
}

/// Pair the half-edges of every non-manifold edge whose triangles alternate in
/// direction around it, as at two solids that touch along an edge.
///
/// The triangles around the edge are ordered by their angle about it. In a
/// valid arrangement consecutive triangles run in opposite directions; the two
/// faces that bound each wedge of material become twins. Returns the number of
/// edges paired. An edge with a direction imbalance, equal angles, or two
/// consecutive triangles of the same direction stays unpaired.
/// When `allow_coincident` is true, two opposite-direction triangles at the
/// same angle may pair to restore alternating directions.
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
    let mut paired = 0;
    let mut start = 0;
    while start < entries.len() {
        let key = entries.get(start).map(|&(lo, hi, _)| (lo, hi));
        let mut end = start + 1;
        while entries.get(end).map(|&(lo, hi, _)| (lo, hi)) == key {
            end += 1;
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
                .get((i + 1) % order.len())
                .ok_or(MeshBrepError::Internal("angular order"))?;
            if !forward && next_forward {
                *twin.slot_mut(to_usize(he)?)? = next;
                *twin.slot_mut(to_usize(next)?)? = he;
            }
        }
        *non_manifold_edges = non_manifold_edges
            .checked_sub(1)
            .ok_or(MeshBrepError::Internal("non-manifold count"))?;
        paired += 1;
    }
    Ok(paired)
}

/// The half-edges of one edge `lo..hi` with their direction flag, in
/// increasing angle about the edge; `None` when they do not alternate in
/// direction or two share an angle (unless `allow_coincident` permits swapping
/// a tied opposite-direction pair).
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
    let length = norm(axis);
    if length <= 0.0 {
        return Ok(None);
    }
    let d = [axis[0] / length, axis[1] / length, axis[2] / length];
    let helper = if d[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let e1_raw = cross(d, helper);
    let e1_norm = norm(e1_raw);
    let e1 = [
        e1_raw[0] / e1_norm,
        e1_raw[1] / e1_norm,
        e1_raw[2] / e1_norm,
    ];
    let e2 = cross(d, e1);
    let mut items: Vec<(f64, u32, bool)> = Vec::with_capacity(group.len());
    let mut forward_count = 0;
    for &(_, _, he) in group {
        let he_u = to_usize(he)?;
        let forward = mesh.from(he_u)? == lo;
        if forward {
            forward_count += 1;
        }
        let tri = mesh.tris.slot(he_u / 3)?;
        let apex = *mesh.pos.slot(to_usize(corner(tri, (he_u % 3 + 2) % 3)?)?)?;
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
    if forward_count * 2 != group.len() {
        return Ok(None);
    }
    items.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut ordered = items;
    if !allow_coincident {
        for (i, item) in ordered.iter().enumerate() {
            let next = ordered
                .get((i + 1) % ordered.len())
                .ok_or(MeshBrepError::Internal("angular order"))?;
            let gap = if i + 1 == ordered.len() {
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
    // Coincident triangles at the same angle (a zero-gap seam or back-to-back
    // face pair) can sit in either order after sorting by half-edge id. Swap a
    // tied pair when doing so restores alternating directions around the edge.
    if !ordered_alternates(&ordered) {
        let n = ordered.len();
        for start_i in 0..n {
            let next_i = (start_i + 1) % n;
            let prev_i = if start_i == 0 { n - 1 } else { start_i - 1 };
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
        items
            .get((i + 1) % items.len())
            .is_some_and(|next| item.2 != next.2)
    })
}
