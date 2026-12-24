// SPDX-License-Identifier: Apache-2.0
//! Deterministic vertex welding.

use cadmpeg_ir::math::point_grid::PointGrid;

use super::geom::{NONE, V3};
use super::MeshBrepError;

/// Welded vertex table.
pub(super) struct Welded {
    /// Representative positions, numbered in order of first use.
    pub(super) positions: Vec<V3>,
    /// Input index to welded index; `NONE` for unreferenced input points.
    pub(super) map: Vec<usize>,
}

/// Weld every point referenced by `triangles` to the lowest-numbered
/// representative within `tolerance` (Euclidean), in input order.
pub(super) fn weld(
    positions: &[V3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<Welded, MeshBrepError> {
    let mut used = vec![false; positions.len()];
    for triangle in triangles {
        for &index in triangle {
            let slot = usize::try_from(index)
                .ok()
                .and_then(|i| used.get_mut(i))
                .ok_or(MeshBrepError::Internal("triangle index out of range"))?;
            *slot = true;
        }
    }
    Ok(weld_marked(positions, &used, tolerance))
}

/// Weld the points flagged in `used` to the lowest-numbered representative
/// within `tolerance`; unflagged points map to `NONE`.
pub(super) fn weld_marked(positions: &[V3], used: &[bool], tolerance: f64) -> Welded {
    let mut grid = PointGrid::<V3, 3>::new(tolerance);
    let map = positions
        .iter()
        .zip(used)
        .map(|(position, used)| if *used { grid.weld(*position) } else { NONE })
        .collect();
    Welded {
        positions: grid.into_points(),
        map,
    }
}
