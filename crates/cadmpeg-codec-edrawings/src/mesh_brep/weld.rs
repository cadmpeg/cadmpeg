// SPDX-License-Identifier: Apache-2.0
//! Deterministic spatial-grid vertex welding.

use super::geom::{cell_of, sub, to_u32, to_usize, Slot, SpatialGrid, NONE, V3};
use super::MeshBrepError;

/// Welded vertex table.
pub(super) struct Welded {
    /// Representative positions, numbered in order of first use.
    pub(super) positions: Vec<V3>,
    /// Input index to welded index; [`NONE`] for unreferenced input points.
    pub(super) map: Vec<u32>,
}

/// Weld every point referenced by `triangles` to the lowest-numbered
/// representative within `tolerance` (Euclidean). Points are visited in input
/// order and the 27 grid cells around each point are searched, so two points
/// closer than the tolerance weld even when they straddle a cell boundary.
pub(super) fn weld(
    positions: &[V3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<Welded, MeshBrepError> {
    let mut used = vec![false; positions.len()];
    let mut used_count = 0_usize;
    for triangle in triangles {
        for &index in triangle {
            let slot = usize::try_from(index)
                .ok()
                .and_then(|i| used.get_mut(i))
                .ok_or(MeshBrepError::Internal("triangle index out of range"))?;
            if !*slot {
                *slot = true;
                used_count += 1;
            }
        }
    }
    let inverse = 1.0 / tolerance;
    let limit = tolerance * tolerance;
    let mut grid = SpatialGrid::with_capacity(used_count);
    let mut welded = Welded {
        positions: Vec::with_capacity(used_count),
        map: vec![NONE; positions.len()],
    };
    for (index, (&position, &is_used)) in positions.iter().zip(&used).enumerate() {
        if !is_used {
            continue;
        }
        let cell = cell_of(position, inverse)?;
        let mut best = NONE;
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                for dz in -1_i64..=1 {
                    let (Some(x), Some(y), Some(z)) = (
                        cell[0].checked_add(dx),
                        cell[1].checked_add(dy),
                        cell[2].checked_add(dz),
                    ) else {
                        continue;
                    };
                    for candidate in grid.iter_cell([x, y, z]) {
                        if candidate >= best {
                            continue;
                        }
                        let delta = sub(*welded.positions.slot(to_usize(candidate)?)?, position);
                        let distance2 =
                            delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
                        if distance2 <= limit {
                            best = candidate;
                        }
                    }
                }
            }
        }
        let target = if best == NONE {
            let id = to_u32(welded.positions.len())?;
            welded.positions.push(position);
            grid.insert(cell, id)?;
            id
        } else {
            best
        };
        *welded.map.slot_mut(index)? = target;
    }
    Ok(welded)
}

/// Weld only the vertices listed in sorted ascending order in `subset`.
/// Returns `(representatives, merged_count)` where `representatives[i]` is the
/// original vertex index chosen for `subset[i]`.
pub(super) fn weld_subset(
    positions: &[V3],
    subset: &[u32],
    tolerance: f64,
) -> Result<(Vec<u32>, usize), MeshBrepError> {
    let inverse = 1.0 / tolerance;
    let limit = tolerance * tolerance;
    let mut grid = SpatialGrid::with_capacity(subset.len());
    let mut kept: Vec<u32> = Vec::with_capacity(subset.len());
    let mut reps: Vec<u32> = Vec::with_capacity(subset.len());
    let mut merged = 0_usize;
    for &vertex in subset {
        let position = *positions.slot(to_usize(vertex)?)?;
        let cell = cell_of(position, inverse)?;
        let mut best = NONE;
        for dx in -1_i64..=1 {
            for dy in -1_i64..=1 {
                for dz in -1_i64..=1 {
                    let (Some(x), Some(y), Some(z)) = (
                        cell[0].checked_add(dx),
                        cell[1].checked_add(dy),
                        cell[2].checked_add(dz),
                    ) else {
                        continue;
                    };
                    for candidate in grid.iter_cell([x, y, z]) {
                        if candidate >= best {
                            continue;
                        }
                        let orig = *kept.slot(to_usize(candidate)?)?;
                        let delta = sub(*positions.slot(to_usize(orig)?)?, position);
                        let distance2 =
                            delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2];
                        if distance2 <= limit {
                            best = candidate;
                        }
                    }
                }
            }
        }
        if best == NONE {
            let slot = to_u32(kept.len())?;
            kept.push(vertex);
            grid.insert(cell, slot)?;
            reps.push(vertex);
        } else {
            reps.push(*kept.slot(to_usize(best)?)?);
            merged += 1;
        }
    }
    Ok((reps, merged))
}
