// SPDX-License-Identifier: Apache-2.0
//! Small vector helpers and checked slot access.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::BuildHasherDefault;

use cadmpeg_core::convert::truncate_f64_to_i64;

use super::MeshBrepError;

/// A point or vector in millimetres.
pub(super) type V3 = [f64; 3];

/// Sentinel for "no index" in dense index tables.
pub(super) const NONE: usize = usize::MAX;

/// One cell of a spatial hash grid.
pub(super) type Cell = [i64; 3];

/// Flat cell-to-items spatial grid without per-cell heap allocations.
pub(super) struct SpatialGrid {
    heads: HashMap<Cell, usize, BuildHasherDefault<DefaultHasher>>,
    items: Vec<usize>,
    next: Vec<usize>,
}

impl SpatialGrid {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            heads: HashMap::with_capacity_and_hasher(
                capacity,
                BuildHasherDefault::<DefaultHasher>::default(),
            ),
            items: Vec::with_capacity(capacity),
            next: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn insert(&mut self, cell: Cell, item: usize) {
        let slot = self.items.len();
        self.items.push(item);
        let prev = self.heads.insert(cell, slot).unwrap_or(NONE);
        self.next.push(prev);
    }

    pub(super) fn iter_cell(&self, cell: Cell) -> CellIter<'_> {
        let cursor = self.heads.get(&cell).copied().unwrap_or(NONE);
        CellIter { grid: self, cursor }
    }
}

pub(super) struct CellIter<'a> {
    grid: &'a SpatialGrid,
    cursor: usize,
}

impl Iterator for CellIter<'_> {
    type Item = usize;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor == NONE {
            return None;
        }
        let slot = self.cursor;
        let item = self.grid.items.get(slot).copied()?;
        self.cursor = self.grid.next.get(slot).copied().unwrap_or(NONE);
        Some(item)
    }
}

/// The cell of `p` in the grid of edge `1 / inverse`.
pub(super) fn cell_of(p: V3, inverse: f64) -> Result<Cell, MeshBrepError> {
    let mut cell = [0_i64; 3];
    for (slot, coordinate) in cell.iter_mut().zip(p) {
        *slot = truncate_f64_to_i64((coordinate * inverse).floor())
            .ok_or(MeshBrepError::CoordinateTooLarge)?;
    }
    Ok(cell)
}

pub(super) fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub(super) fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn norm(a: V3) -> f64 {
    dot(a, a).sqrt()
}

/// Distance from `p` to the closed segment `a..b` (a point when `a == b`).
pub(super) fn point_segment_distance(p: V3, a: V3, b: V3) -> f64 {
    let ab = sub(b, a);
    let ap = sub(p, a);
    let len2 = dot(ab, ab);
    let t = if len2 > 0.0 {
        (dot(ap, ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let foot = [a[0] + ab[0] * t, a[1] + ab[1] * t, a[2] + ab[2] * t];
    norm(sub(p, foot))
}

/// Bounds-checked element access that reports a broken internal invariant
/// instead of panicking.
pub(super) trait Slot<T> {
    fn slot(&self, index: usize) -> Result<&T, MeshBrepError>;
    fn slot_mut(&mut self, index: usize) -> Result<&mut T, MeshBrepError>;
}

impl<T> Slot<T> for [T] {
    fn slot(&self, index: usize) -> Result<&T, MeshBrepError> {
        self.get(index)
            .ok_or(MeshBrepError::Internal("index out of range"))
    }

    fn slot_mut(&mut self, index: usize) -> Result<&mut T, MeshBrepError> {
        self.get_mut(index)
            .ok_or(MeshBrepError::Internal("index out of range"))
    }
}

/// Vertex corner `0..3` of a triangle.
pub(super) fn corner(tri: &[usize; 3], k: usize) -> Result<usize, MeshBrepError> {
    tri.get(k)
        .copied()
        .ok_or(MeshBrepError::Internal("triangle corner out of range"))
}
