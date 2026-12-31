// SPDX-License-Identifier: Apache-2.0
//! Small vector helpers and checked slot access.

use super::MeshBrepError;

pub(super) type V3 = [f64; 3];

pub(super) const NONE: u32 = u32::MAX;

pub(super) fn to_usize(value: u32) -> Result<usize, MeshBrepError> {
    usize::try_from(value).map_err(|_| MeshBrepError::Internal("index conversion"))
}

pub(super) fn to_u32(value: usize) -> Result<u32, MeshBrepError> {
    let out = u32::try_from(value).map_err(|_| MeshBrepError::Internal("index overflow"))?;
    if out == NONE {
        return Err(MeshBrepError::Internal("index overflow"));
    }
    Ok(out)
}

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

pub(super) fn corner(tri: &[u32; 3], k: usize) -> Result<u32, MeshBrepError> {
    tri.get(k)
        .copied()
        .ok_or(MeshBrepError::Internal("triangle corner out of range"))
}
