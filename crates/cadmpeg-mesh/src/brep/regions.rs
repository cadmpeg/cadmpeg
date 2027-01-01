// SPDX-License-Identifier: Apache-2.0
//! Coplanar region growing.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;

use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::math::array::{dot, sub};

use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::mesh::Mesh;
use super::shape::Shape;
use super::MeshBrepError;

pub(super) struct Region {
    pub(super) origin: V3,
    pub(super) normal: V3,
    /// The curved surface, and 1 where the face looks along its natural normal
    /// or -1 where it looks against it. `None` is a plane.
    pub(super) shape: Option<(Shape, f64)>,
    /// The axis and the reference direction of a curved surface. Its seam and,
    /// where possible, its poles are away from the face.
    pub(super) frame: Option<(V3, V3)>,
}

impl Region {
    /// The carrier of the face.
    pub(super) fn carrier(&self) -> Shape {
        self.shape.map_or(
            Shape::Plane {
                origin: self.origin,
                normal: self.normal,
            },
            |(shape, _)| shape,
        )
    }
}

pub(super) struct Regions {
    pub(super) list: Vec<Region>,
    pub(super) region_of: Vec<u32>,
}

struct Grower<'a> {
    mesh: &'a Mesh,
    twin: &'a [u32],
    mark: Vec<u32>,
    stamp: u32,
    /// Farthest distance of a vertex from the plane of its region.
    tolerance: f64,
    /// Whether a triangle may tilt as far as the tolerance lets it.
    loose: bool,
}

impl Grower<'_> {
    fn fits(&self, t: usize, origin: V3, normal: V3) -> Result<bool, MeshBrepError> {
        let least = if self.loose {
            0.0
        } else {
            *self.mesh.min_cos.slot(t)?
        };
        if dot(normal, *self.mesh.normal.slot(t)?) < least {
            return Ok(false);
        }
        for &vertex in self.mesh.tris.slot(t)? {
            let offset = dot(normal, sub(*self.mesh.pos.slot(to_usize(vertex)?)?, origin));
            if offset.abs() > self.tolerance {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn grow(
        &mut self,
        region_of: &[u32],
        start: usize,
        origin: V3,
        normal: V3,
    ) -> Result<Vec<u32>, MeshBrepError> {
        if self.stamp == u32::MAX {
            self.mark.fill(0);
            self.stamp = 0;
        }
        self.stamp = self
            .stamp
            .checked_add(1)
            .ok_or(MeshBrepError::Internal("region stamp overflow"))?;
        let stamp = self.stamp;
        *self.mark.slot_mut(start)? = stamp;
        let group = (!self.mesh.groups.is_empty())
            .then(|| self.mesh.groups.slot(start))
            .transpose()?
            .copied();
        let mut stack = vec![to_u32(start)?];
        let mut members = Vec::new();
        while let Some(t_u32) = stack.pop() {
            members.push(t_u32);
            let t = to_usize(t_u32)?;
            for k in 0..3 {
                let he = t
                    .checked_mul(3)
                    .and_then(|base| base.checked_add(k))
                    .ok_or(MeshBrepError::Internal("half-edge index overflow"))?;
                let neighbour = *self.twin.slot(he)?;
                if neighbour == NONE {
                    continue;
                }
                let u = to_usize(neighbour)? / 3;
                if *region_of.slot(u)? != NONE || *self.mark.slot(u)? == stamp {
                    continue;
                }
                if let Some(group) = group {
                    if *self.mesh.groups.slot(u)? != group {
                        continue;
                    }
                }
                *self.mark.slot_mut(u)? = stamp;
                if self.fits(u, origin, normal)? {
                    stack.push(to_u32(u)?);
                }
            }
        }
        Ok(members)
    }
}

impl Regions {
    /// Gives each connected part of a region a region of its own. The parts of a
    /// curved region keep its frame, whose reference direction points away from
    /// all of them.
    pub(super) fn separate(&mut self, twin: &[u32]) -> Result<(), MeshBrepError> {
        let mut seen = vec![false; self.region_of.len()];
        let mut met = vec![false; self.list.len()];
        for start in 0..seen.len() {
            let region = *self.region_of.slot(start)?;
            if *seen.slot(start)? {
                continue;
            }
            let again = std::mem::replace(met.slot_mut(to_usize(region)?)?, true);
            let index = if again {
                let whole = self.list.slot(to_usize(region)?)?;
                let part = Region {
                    origin: whole.origin,
                    normal: whole.normal,
                    shape: whole.shape,
                    frame: whole.frame,
                };
                let number = to_u32(self.list.len())?;
                self.list.push(part);
                met.push(true);
                number
            } else {
                region
            };
            *seen.slot_mut(start)? = true;
            let mut pending = vec![start];
            while let Some(t) = pending.pop() {
                for k in 0..3 {
                    let corner = (t.checked_mul(3).and_then(|first| first.checked_add(k)))
                        .ok_or(MeshBrepError::Internal("half-edge index overflow"))?;
                    let other = *twin.slot(corner)?;
                    if other == NONE {
                        continue;
                    }
                    let next = to_usize(other)? / 3;
                    if !*seen.slot(next)? && *self.region_of.slot(next)? == region {
                        *seen.slot_mut(next)? = true;
                        pending.push(next);
                    }
                }
                *self.region_of.slot_mut(t)? = index;
            }
        }
        Ok(())
    }

    /// Whether region `index` is a curved face.
    pub(super) fn curved(&self, index: u32) -> bool {
        usize::try_from(index)
            .ok()
            .and_then(|index| self.list.get(index))
            .is_some_and(|region| region.shape.is_some())
    }

    /// Whether a curved face is on a side of the half-edge `he`.
    pub(super) fn beside_curved(&self, he: usize, twin: &[u32]) -> Result<bool, MeshBrepError> {
        let other = *twin.slot(he)?;
        Ok(self.curved(*self.region_of.slot(he / 3)?)
            || (other != NONE && self.curved(*self.region_of.slot(to_usize(other)? / 3)?)))
    }

    pub(super) fn split_into_triangles(
        &mut self,
        mesh: &Mesh,
        split: &[usize],
    ) -> Result<(), MeshBrepError> {
        if split.is_empty() {
            return Ok(());
        }
        let mut groups: HashMap<usize, Vec<usize>, FastBuildHasher> =
            HashMap::with_capacity_and_hasher(split.len(), FastBuildHasher::default());
        for &r in split {
            groups.insert(r, Vec::new());
        }
        for (t, &r_u32) in self.region_of.iter().enumerate() {
            let r = to_usize(r_u32)?;
            if let Some(group) = groups.get_mut(&r) {
                group.push(t);
            }
        }
        for &region in split {
            let Some(members) = groups.remove(&region) else {
                continue;
            };
            for (position, &t) in members.iter().enumerate() {
                let plane = Region {
                    origin: centroid(mesh, t)?,
                    normal: *mesh.normal.slot(t)?,
                    shape: None,
                    frame: None,
                };
                if position == 0 {
                    *self.list.slot_mut(region)? = plane;
                } else {
                    *self.region_of.slot_mut(t)? = to_u32(self.list.len())?;
                    self.list.push(plane);
                }
            }
        }
        Ok(())
    }
}

fn centroid(mesh: &Mesh, t: usize) -> Result<V3, MeshBrepError> {
    let mut sum = [0.0; 3];
    for &vertex in mesh.tris.slot(t)? {
        let p = *mesh.pos.slot(to_usize(vertex)?)?;
        sum = [sum[0] + p[0], sum[1] + p[1], sum[2] + p[2]];
    }
    Ok([sum[0] / 3.0, sum[1] / 3.0, sum[2] / 3.0])
}

// resource-cap: MAX_SEED_REGROWS = 4
const MAX_SEED_REGROWS: usize = 8;

pub(super) fn build(mesh: &Mesh, twin: &[u32]) -> Result<Regions, MeshBrepError> {
    grown(Grower {
        mesh,
        twin,
        mark: (0..mesh.tris.len()).map(|_| 0).collect(),
        stamp: 0,
        tolerance: mesh.plane_tolerance(),
        loose: false,
    })
}

/// Regions with every vertex within `tolerance` of their planes.
pub(super) fn build_within(
    mesh: &Mesh,
    twin: &[u32],
    tolerance: f64,
) -> Result<Regions, MeshBrepError> {
    grown(Grower {
        mesh,
        twin,
        mark: (0..mesh.tris.len()).map(|_| 0).collect(),
        stamp: 0,
        tolerance,
        loose: true,
    })
}

fn grown(mut grower: Grower<'_>) -> Result<Regions, MeshBrepError> {
    let mesh = grower.mesh;
    let count = mesh.tris.len();
    let mut regions = Regions {
        list: Vec::new(),
        region_of: (0..count).map(|_| NONE).collect(),
    };
    for seed in 0..count {
        let mut retries = 0_usize;
        while *regions.region_of.slot(seed)? == NONE {
            if retries >= MAX_SEED_REGROWS {
                let index = to_u32(regions.list.len())?;
                *regions.region_of.slot_mut(seed)? = index;
                regions.list.push(Region {
                    origin: centroid(mesh, seed)?,
                    normal: *mesh.normal.slot(seed)?,
                    shape: None,
                    frame: None,
                });
                break;
            }
            grow_region(&mut grower, &mut regions, seed)?;
            retries = retries
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("region retry count overflow"))?;
        }
    }
    Ok(regions)
}

fn grow_region(
    grower: &mut Grower<'_>,
    regions: &mut Regions,
    seed: usize,
) -> Result<(), MeshBrepError> {
    let mesh = grower.mesh;
    let seed_normal = *mesh.normal.slot(seed)?;
    let first = grower.grow(&regions.region_of, seed, centroid(mesh, seed)?, seed_normal)?;
    let mut largest = seed;
    let mut best_area = *mesh.area.slot(seed)?;
    for &t_u32 in &first {
        let t = to_usize(t_u32)?;
        let area = *mesh.area.slot(t)?;
        if area > best_area || (area == best_area && t < largest) {
            largest = t;
            best_area = area;
        }
    }
    let (members, reference) = if largest == seed {
        (first, seed)
    } else {
        drop(first);
        let origin = centroid(mesh, largest)?;
        let normal = *mesh.normal.slot(largest)?;
        (
            grower.grow(&regions.region_of, largest, origin, normal)?,
            largest,
        )
    };
    let index = to_u32(regions.list.len())?;
    for &t in &members {
        *regions.region_of.slot_mut(to_usize(t)?)? = index;
    }
    regions.list.push(Region {
        origin: centroid(mesh, reference)?,
        normal: *mesh.normal.slot(reference)?,
        shape: None,
        frame: None,
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Region, Regions, Shape, NONE};

    #[test]
    fn each_part_of_a_curved_region_is_a_curved_region() {
        let axis = [0.0, 0.0, 1.0];
        let cylinder = Shape::Cylinder {
            origin: [0.0; 3],
            axis,
            radius: 1.0,
        };
        let mut regions = Regions {
            list: vec![Region {
                origin: [1.0, 0.0, 0.0],
                normal: [1.0, 0.0, 0.0],
                shape: Some((cylinder, 1.0)),
                frame: Some((axis, [-1.0, 0.0, 0.0])),
            }],
            region_of: vec![0; 3],
        };
        // The first two triangles share an edge; the third one is apart.
        let twin = [3, NONE, NONE, 0, NONE, NONE, NONE, NONE, NONE];
        regions.separate(&twin).expect("the regions are separate");
        assert_eq!(regions.region_of, [0, 0, 1]);
        assert_eq!(regions.list.len(), 2);
        assert!(regions.curved(0) && regions.curved(1));
        assert_eq!(regions.list[1].frame, regions.list[0].frame);
    }
}
