// SPDX-License-Identifier: Apache-2.0
//! Crease-angle normal recalculation for plain and compressed PRC meshes.
//!
//! Uses a CSR adjacency list built in linear time with counting sort so large
//! meshes remain compact and fast. Crease angles in PRC are always stored in
//! degrees.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::PI;

/// Maximum smoothing groups kept per vertex during crease-angle splitting.
// resource-cap: MAX_SMOOTH_GROUPS = 1
const MAX_SMOOTH_GROUPS: usize = 16;
/// Degenerate area-weighted normal threshold below which `[0, 0, 1]` is emitted.
const MIN_NORMAL_LENGTH_SQ: f64 = 1e-24;
/// Fallback unit normal emitted for zero-area triangles.
const FALLBACK_NORMAL: [f64; 3] = [0.0, 0.0, 1.0];

/// Result of crease-angle normal computation.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ComputedNormals {
    /// Unit normal vectors indexed by `corner_normals`.
    pub(crate) normals: Vec<[f64; 3]>,
    /// Per-triangle normal indices matching the input triangle winding.
    pub(crate) corner_normals: Vec<[u32; 3]>,
}

/// Computes area-weighted crease-split normals from `points`, `triangles`, and
/// `crease_angle_deg` (always in degrees).
///
/// When `crease_angle_deg <= 0.0`, every triangle corner keeps its own flat
/// triangle normal.
pub(crate) fn compute_crease_normals(
    points: &[[f64; 3]],
    triangles: &[[u32; 3]],
    crease_angle_deg: f64,
) -> ComputedNormals {
    let tri_count = triangles.len();
    if tri_count == 0 || points.is_empty() {
        return ComputedNormals::default();
    }

    let mut face_normals: Vec<[f64; 3]> = Vec::with_capacity(tri_count);
    let mut face_unit: Vec<[f64; 3]> = Vec::with_capacity(tri_count);
    for &[a, b, c] in triangles {
        let pa = point_or_zero(points, a);
        let pb = point_or_zero(points, b);
        let pc = point_or_zero(points, c);
        let ab = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let ac = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let raw = [
            ab[1] * ac[2] - ab[2] * ac[1],
            ab[2] * ac[0] - ab[0] * ac[2],
            ab[0] * ac[1] - ab[1] * ac[0],
        ];
        let len_sq = raw[0] * raw[0] + raw[1] * raw[1] + raw[2] * raw[2];
        if len_sq > MIN_NORMAL_LENGTH_SQ && len_sq.is_finite() {
            let inv = 1.0 / len_sq.sqrt();
            face_normals.push(raw);
            face_unit.push([raw[0] * inv, raw[1] * inv, raw[2] * inv]);
        } else {
            face_normals.push(FALLBACK_NORMAL);
            face_unit.push(FALLBACK_NORMAL);
        }
    }

    if !(crease_angle_deg > 0.0 && crease_angle_deg.is_finite()) {
        let mut corner_normals = Vec::with_capacity(tri_count);
        for ti in 0..tri_count {
            let idx = u32::try_from(ti).unwrap_or(0);
            corner_normals.push([idx, idx, idx]);
        }
        return ComputedNormals {
            normals: face_unit,
            corner_normals,
        };
    }

    let crease_rad = (crease_angle_deg * (PI / 180.0)).clamp(0.0, PI);
    let cos_thresh = crease_rad.cos();

    // Build CSR vertex -> incident corner list in O(V + T).
    let v_count = points.len();
    let mut offsets: Vec<usize> = filled_vec(v_count.checked_add(1).unwrap_or(v_count), 0);
    for tri in triangles {
        for &v in tri {
            if let Ok(vi) = usize::try_from(v) {
                if let Some(slot) = vi.checked_add(1).and_then(|i| offsets.get_mut(i)) {
                    *slot = slot.checked_add(1).unwrap_or(*slot);
                }
            }
        }
    }
    let mut running = 0usize;
    for offset in &mut offsets {
        running = offset.checked_add(running).unwrap_or(*offset);
        *offset = running;
    }
    let total_corners = offsets.last().copied().unwrap_or(0);
    let mut fill = offsets.clone();
    // Stores packed (triangle_index, corner_slot 0..3).
    let mut adj_tri: Vec<u32> = filled_vec(total_corners, 0);
    let mut adj_slot: Vec<u8> = filled_vec(total_corners, 0);
    for (ti, tri) in triangles.iter().enumerate() {
        let ti_u32 = u32::try_from(ti).unwrap_or(0);
        for (slot_idx, &v) in tri.iter().enumerate() {
            let Ok(vi) = usize::try_from(v) else {
                continue;
            };
            let Some(cursor) = fill.get_mut(vi) else {
                continue;
            };
            let pos = *cursor;
            *cursor = pos.checked_add(1).unwrap_or(pos);
            if let Some(cell) = adj_tri.get_mut(pos) {
                *cell = ti_u32;
            }
            if let Some(cell) = adj_slot.get_mut(pos) {
                *cell = u8::try_from(slot_idx).unwrap_or(0);
            }
        }
    }

    let mut normals: Vec<[f64; 3]> = Vec::new();
    let mut corner_normals: Vec<[u32; 3]> = filled_vec(tri_count, [0; 3]);
    let mut group_sums: Vec<[f64; 3]> = Vec::with_capacity(MAX_SMOOTH_GROUPS);
    let mut group_seed: Vec<[f64; 3]> = Vec::with_capacity(MAX_SMOOTH_GROUPS);
    let mut group_ids: Vec<u32> = Vec::with_capacity(MAX_SMOOTH_GROUPS);

    for vi in 0..v_count {
        let start = offsets.get(vi).copied().unwrap_or(0);
        let end = offsets
            .get(vi.checked_add(1).unwrap_or(v_count))
            .copied()
            .unwrap_or(start);
        if start >= end {
            continue;
        }
        group_sums.clear();
        group_seed.clear();
        group_ids.clear();

        for pos in start..end {
            let ti = adj_tri
                .get(pos)
                .copied()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(0);
            let slot = adj_slot.get(pos).copied().map_or(0, usize::from);
            let un = face_unit.get(ti).copied().unwrap_or(FALLBACK_NORMAL);
            let wn = face_normals.get(ti).copied().unwrap_or(FALLBACK_NORMAL);

            let mut chosen: Option<usize> = None;
            let mut best_dot: f64 = cos_thresh;
            for (gi, seed) in group_seed.iter().enumerate() {
                let dot = seed[0] * un[0] + seed[1] * un[1] + seed[2] * un[2];
                if dot >= best_dot {
                    best_dot = dot;
                    chosen = Some(gi);
                }
            }
            let gi = match chosen {
                Some(idx) => {
                    if let Some(acc) = group_sums.get_mut(idx) {
                        acc[0] += wn[0];
                        acc[1] += wn[1];
                        acc[2] += wn[2];
                    }
                    idx
                }
                None if group_seed.len() < MAX_SMOOTH_GROUPS => {
                    let idx = group_seed.len();
                    let ni = u32::try_from(normals.len()).unwrap_or(0);
                    normals.push(FALLBACK_NORMAL);
                    group_seed.push(un);
                    group_sums.push(wn);
                    group_ids.push(ni);
                    idx
                }
                None => {
                    // When all smoothing slots are full, merge into the closest seed.
                    let mut closest = 0usize;
                    let mut closest_dot = f64::NEG_INFINITY;
                    for (idx, seed) in group_seed.iter().enumerate() {
                        let dot = seed[0] * un[0] + seed[1] * un[1] + seed[2] * un[2];
                        if dot > closest_dot {
                            closest_dot = dot;
                            closest = idx;
                        }
                    }
                    if let Some(acc) = group_sums.get_mut(closest) {
                        acc[0] += wn[0];
                        acc[1] += wn[1];
                        acc[2] += wn[2];
                    }
                    closest
                }
            };
            let ni = group_ids.get(gi).copied().unwrap_or(0);
            if let Some(tri_cn) = corner_normals.get_mut(ti) {
                if let Some(cell) = tri_cn.get_mut(slot) {
                    *cell = ni;
                }
            }
        }

        for (sum, &ni_u32) in group_sums.iter().zip(group_ids.iter()) {
            let len_sq = sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2];
            let unit = if len_sq > MIN_NORMAL_LENGTH_SQ && len_sq.is_finite() {
                let inv = 1.0 / len_sq.sqrt();
                [sum[0] * inv, sum[1] * inv, sum[2] * inv]
            } else {
                FALLBACK_NORMAL
            };
            if let Ok(ni) = usize::try_from(ni_u32) {
                if let Some(cell) = normals.get_mut(ni) {
                    *cell = unit;
                }
            }
        }
    }

    ComputedNormals {
        normals,
        corner_normals,
    }
}

fn filled_vec<T: Clone>(count: usize, value: T) -> Vec<T> {
    let mut out = Vec::with_capacity(count);
    out.resize(count, value);
    out
}

fn point_or_zero(points: &[[f64; 3]], idx: u32) -> [f64; 3] {
    usize::try_from(idx)
        .ok()
        .and_then(|i| points.get(i).copied())
        .unwrap_or([0.0, 0.0, 0.0])
}
