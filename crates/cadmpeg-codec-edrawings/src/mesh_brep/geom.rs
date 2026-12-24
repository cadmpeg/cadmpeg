// SPDX-License-Identifier: Apache-2.0
//! Small vector helpers, fast spatial hashing, and checked slot access.

use std::collections::HashMap;
use std::hash::{BuildHasher, Hasher};

use cadmpeg_core::convert::truncate_f64_to_i64;

use super::MeshBrepError;

/// A point or vector in millimetres.
pub(super) type V3 = [f64; 3];

/// Sentinel for "no index" in dense `u32` index tables.
pub(super) const NONE: u32 = u32::MAX;

/// One cell of a spatial hash grid.
pub(super) type Cell = [i64; 3];

const FAST_HASH_K: u64 = 0x517c_c1b7_2722_0a95;

/// Deterministic non-cryptographic hasher for integer grid keys.
#[derive(Default)]
pub(super) struct FastBuildHasher;

pub(super) struct FastHasher(u64);

impl BuildHasher for FastBuildHasher {
    type Hasher = FastHasher;

    fn build_hasher(&self) -> Self::Hasher {
        FastHasher(0)
    }
}

impl FastHasher {
    fn mix(&mut self, bits: u64) {
        // wrapping-exception: modular 64-bit hash mixing is defined modulo 2^64
        self.0 = (self.0.rotate_left(5) ^ bits).wrapping_mul(FAST_HASH_K);
    }
}

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        let mut h = self.0;
        h ^= h >> 33;
        // wrapping-exception: modular 64-bit hash finalizer is defined modulo 2^64
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        h ^= h >> 33;
        // wrapping-exception: modular 64-bit hash finalizer is defined modulo 2^64
        h = h.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        h ^= h >> 33;
        h
    }

    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            if let Ok(word) = <[u8; 8]>::try_from(chunk) {
                self.mix(u64::from_ne_bytes(word));
            }
        }
        for &byte in chunks.remainder() {
            self.mix(u64::from(byte));
        }
    }

    fn write_u32(&mut self, value: u32) {
        self.mix(u64::from(value));
    }

    fn write_u64(&mut self, value: u64) {
        self.mix(value);
    }

    fn write_i64(&mut self, value: i64) {
        self.mix(u64::from_ne_bytes(value.to_ne_bytes()));
    }

    fn write_usize(&mut self, value: usize) {
        self.write(&value.to_ne_bytes());
    }
}

/// Convert a `u32` index to `usize`.
pub(super) fn to_usize(value: u32) -> Result<usize, MeshBrepError> {
    usize::try_from(value).map_err(|_| MeshBrepError::Internal("index conversion"))
}

/// Convert a `usize` index to `u32`, excluding [`NONE`].
pub(super) fn to_u32(value: usize) -> Result<u32, MeshBrepError> {
    let out = u32::try_from(value).map_err(|_| MeshBrepError::Internal("index overflow"))?;
    if out == NONE {
        return Err(MeshBrepError::Internal("index overflow"));
    }
    Ok(out)
}

/// Flat cell-to-items spatial grid without per-cell heap allocations.
pub(super) struct SpatialGrid {
    heads: HashMap<Cell, u32, FastBuildHasher>,
    items: Vec<u32>,
    next: Vec<u32>,
}

impl SpatialGrid {
    pub(super) fn with_capacity(capacity: usize) -> Self {
        Self {
            heads: HashMap::with_capacity_and_hasher(capacity, FastBuildHasher),
            items: Vec::with_capacity(capacity),
            next: Vec::with_capacity(capacity),
        }
    }

    pub(super) fn insert(&mut self, cell: Cell, item: u32) -> Result<(), MeshBrepError> {
        let slot = to_u32(self.items.len())?;
        self.items.push(item);
        let prev = self.heads.insert(cell, slot).unwrap_or(NONE);
        self.next.push(prev);
        Ok(())
    }

    pub(super) fn iter_cell(&self, cell: Cell) -> CellIter<'_> {
        let cursor = self.heads.get(&cell).copied().unwrap_or(NONE);
        CellIter { grid: self, cursor }
    }
}

pub(super) struct CellIter<'a> {
    grid: &'a SpatialGrid,
    cursor: u32,
}

impl Iterator for CellIter<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<Self::Item> {
        if self.cursor == NONE {
            return None;
        }
        let slot = usize::try_from(self.cursor).ok()?;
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
pub(super) fn corner(tri: &[u32; 3], k: usize) -> Result<u32, MeshBrepError> {
    tri.get(k)
        .copied()
        .ok_or(MeshBrepError::Internal("triangle corner out of range"))
}
