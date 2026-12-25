// SPDX-License-Identifier: Apache-2.0
//! Cleaned triangle soup: welded vertices, no degenerate triangles.

use super::geom::{corner, dot, norm, sub, to_usize, Slot, NONE, V3};
use super::weld::Welded;
use super::{
    MeshBrepError, MIN_TRIANGLE_AREA_MM2, PLANE_ANGLE_TOLERANCE_RAD, PLANE_DISTANCE_TOLERANCE_MM,
    SLIVER_ANGLE_LIMIT_RAD,
};
use cadmpeg_ir::math::array::cross;

/// Welded, non-degenerate triangles. Half-edge `3 * t + k` runs from corner
/// `k` of triangle `t` to corner `(k + 1) % 3`.
pub(super) struct Mesh {
    pub(super) pos: Vec<V3>,
    pub(super) tris: Vec<[u32; 3]>,
    /// Optional group number aligned with `tris`. Empty when ungrouped.
    pub(super) groups: Vec<u32>,
    /// Unit normal per triangle (right-hand rule).
    pub(super) normal: Vec<V3>,
    pub(super) area: Vec<f64>,
    /// Smallest admissible dot product between a region normal and this
    /// triangle's normal. Thin triangles get a looser bound because their
    /// computed normal is poorly conditioned.
    pub(super) min_cos: Vec<f64>,
    pub(super) dropped: usize,
    pub(super) signed_volume: f64,
}

impl Mesh {
    pub(super) fn build(
        welded: Welded,
        triangles: &[[u32; 3]],
        groups: Option<&[u32]>,
    ) -> Result<Self, MeshBrepError> {
        let Welded { positions, map } = welded;
        let mut mesh = Self {
            pos: positions,
            tris: Vec::with_capacity(triangles.len()),
            groups: if groups.is_some() {
                Vec::with_capacity(triangles.len())
            } else {
                Vec::new()
            },
            normal: Vec::with_capacity(triangles.len()),
            area: Vec::with_capacity(triangles.len()),
            min_cos: Vec::with_capacity(triangles.len()),
            dropped: 0,
            signed_volume: 0.0,
        };
        for (tri_idx, triangle) in triangles.iter().enumerate() {
            let mut ids = [0_u32; 3];
            for (slot, &index) in ids.iter_mut().zip(triangle) {
                *slot = *map.slot(to_usize(index)?)?;
            }
            if mesh.push(ids, MIN_TRIANGLE_AREA_MM2)? {
                if let Some(groups) = groups {
                    mesh.groups.push(*groups.slot(tri_idx)?);
                }
            }
        }
        Ok(mesh)
    }

    /// Append triangle `ids` unless it is degenerate: a repeated or missing
    /// vertex, or an area below `min_area` (a zero area is always degenerate).
    fn push(&mut self, ids: [u32; 3], min_area: f64) -> Result<bool, MeshBrepError> {
        let [a, b, c] = ids;
        if a == b || b == c || a == c || a == NONE || b == NONE || c == NONE {
            self.dropped += 1;
            return Ok(false);
        }
        let (pa, pb, pc) = (
            *self.pos.slot(to_usize(a)?)?,
            *self.pos.slot(to_usize(b)?)?,
            *self.pos.slot(to_usize(c)?)?,
        );
        let normal_vector = cross(sub(pb, pa), sub(pc, pa));
        let double_area = norm(normal_vector);
        let area = 0.5 * double_area;
        if area.is_nan() || area < min_area || area <= 0.0 {
            self.dropped += 1;
            return Ok(false);
        }
        let longest = norm(sub(pb, pa))
            .max(norm(sub(pc, pb)))
            .max(norm(sub(pa, pc)));
        let altitude = double_area / longest;
        let slack = (2.0 * PLANE_DISTANCE_TOLERANCE_MM / altitude)
            .atan()
            .clamp(PLANE_ANGLE_TOLERANCE_RAD, SLIVER_ANGLE_LIMIT_RAD);
        self.tris.push(ids);
        self.normal.push([
            normal_vector[0] / double_area,
            normal_vector[1] / double_area,
            normal_vector[2] / double_area,
        ]);
        self.area.push(area);
        self.min_cos.push(slack.cos());
        self.signed_volume += dot(pa, cross(pb, pc)) / 6.0;
        Ok(true)
    }

    /// Replace the triangles in place while keeping `self.pos` without copying.
    /// When `groups` is `Some`, keeps the group of each surviving triangle.
    /// Only triangles with a repeated vertex or zero area are dropped. Returns
    /// whether any triangle was dropped.
    pub(super) fn replace_triangles(
        &mut self,
        tris: &[[u32; 3]],
        groups: Option<&[u32]>,
    ) -> Result<bool, MeshBrepError> {
        self.tris = Vec::with_capacity(tris.len());
        self.groups = if groups.is_some() {
            Vec::with_capacity(tris.len())
        } else {
            Vec::new()
        };
        self.normal.clear();
        self.area.clear();
        self.min_cos.clear();
        self.normal.reserve(tris.len());
        self.area.reserve(tris.len());
        self.min_cos.reserve(tris.len());
        self.signed_volume = 0.0;
        let mut dropped_any = false;
        for (tri_idx, &ids) in tris.iter().enumerate() {
            if self.push(ids, 0.0)? {
                if let Some(groups) = groups {
                    self.groups.push(*groups.slot(tri_idx)?);
                }
            } else {
                dropped_any = true;
            }
        }
        Ok(dropped_any)
    }

    /// Start vertex of half-edge `he`.
    pub(super) fn from(&self, he: usize) -> Result<u32, MeshBrepError> {
        corner(self.tris.slot(he / 3)?, he % 3)
    }

    /// End vertex of half-edge `he`.
    pub(super) fn to(&self, he: usize) -> Result<u32, MeshBrepError> {
        corner(self.tris.slot(he / 3)?, (he % 3 + 1) % 3)
    }
}

/// Next half-edge around the same triangle.
pub(super) const fn next_in_triangle(he: usize) -> usize {
    3 * (he / 3) + (he % 3 + 1) % 3
}
