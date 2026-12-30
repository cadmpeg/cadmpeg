// SPDX-License-Identifier: Apache-2.0
//! Deterministic vertex welding.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::math::point_grid::PointGrid;

use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::MeshBrepError;

pub(super) struct Welded {
    pub(super) positions: Vec<V3>,
    pub(super) map: Vec<u32>,
}

pub(super) fn weld(
    positions: &[V3],
    triangles: &[[u32; 3]],
    tolerance: f64,
) -> Result<Welded, MeshBrepError> {
    let mut used = vec![false; positions.len()];
    for triangle in triangles {
        for &index in triangle {
            *used
                .get_mut(to_usize(index)?)
                .ok_or(MeshBrepError::Internal("triangle index out of range"))? = true;
        }
    }
    let mut grid = PointGrid::new(tolerance);
    let mut map = vec![NONE; positions.len()];
    for ((&position, used), target) in positions.iter().zip(used).zip(&mut map) {
        if used {
            *target = to_u32(grid.weld(position))?;
        }
    }
    Ok(Welded {
        positions: grid.into_points(),
        map,
    })
}

pub(super) fn weld_subset(
    positions: &[V3],
    subset: &[u32],
    tolerance: f64,
) -> Result<(Vec<u32>, usize), MeshBrepError> {
    let mut grid = PointGrid::new(tolerance);
    let mut kept: Vec<u32> = Vec::new();
    let mut reps: Vec<u32> = Vec::with_capacity(subset.len());
    for &vertex in subset {
        let number = grid.weld(*positions.slot(to_usize(vertex)?)?);
        if number == kept.len() {
            kept.push(vertex);
        }
        reps.push(*kept.slot(number)?);
    }
    let merged = subset
        .len()
        .checked_sub(kept.len())
        .ok_or(MeshBrepError::Internal("welded subset exceeds input"))?;
    Ok((reps, merged))
}
