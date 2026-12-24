// SPDX-License-Identifier: Apache-2.0
//! Deterministic spatial-grid vertex welding.

use super::geom::{cell_of, sub, Slot, SpatialGrid, NONE, V3};
use super::MeshBrepError;

/// Welded vertex table.
pub(super) struct Welded {
    /// Representative positions, numbered in order of first use.
    pub(super) positions: Vec<V3>,
    /// Input index to welded index; `NONE` for unreferenced input points.
    pub(super) map: Vec<usize>,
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
    let mut used = (0..positions.len()).map(|_| false).collect::<Vec<_>>();
    for triangle in triangles {
        for &index in triangle {
            let slot = usize::try_from(index)
                .ok()
                .and_then(|i| used.get_mut(i))
                .ok_or(MeshBrepError::Internal("triangle index out of range"))?;
            *slot = true;
        }
    }
    weld_marked(positions, &used, tolerance)
}

/// Weld the points flagged in `used` to the lowest-numbered representative
/// within `tolerance`; unflagged points map to `NONE`.
pub(super) fn weld_marked(
    positions: &[V3],
    used: &[bool],
    tolerance: f64,
) -> Result<Welded, MeshBrepError> {
    let inverse = 1.0 / tolerance;
    let limit = tolerance * tolerance;
    let used_count = used.iter().filter(|&&flag| flag).count();
    let mut grid = SpatialGrid::with_capacity(used_count);
    let mut welded = Welded {
        positions: Vec::with_capacity(used_count),
        map: (0..positions.len()).map(|_| NONE).collect(),
    };
    for (index, (&position, &is_used)) in positions.iter().zip(used).enumerate() {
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
                        let delta = sub(*welded.positions.slot(candidate)?, position);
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
            let id = welded.positions.len();
            welded.positions.push(position);
            grid.insert(cell, id);
            id
        } else {
            best
        };
        *welded.map.slot_mut(index)? = target;
    }
    Ok(welded)
}
