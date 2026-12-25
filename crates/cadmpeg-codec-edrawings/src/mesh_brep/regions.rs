// SPDX-License-Identifier: Apache-2.0
//! Coplanar region growing.

use std::collections::HashMap;

use cadmpeg_ir::index::FastBuildHasher;

use super::geom::{dot, sub, to_u32, to_usize, Slot, NONE, V3};
use super::mesh::Mesh;
use super::{MeshBrepError, PLANE_DISTANCE_TOLERANCE_MM};

/// One planar region of triangles.
pub(super) struct Region {
    /// A point on the region plane.
    pub(super) origin: V3,
    /// Unit normal, equal to the normal of the reference triangle.
    pub(super) normal: V3,
}

/// Region table and triangle membership.
pub(super) struct Regions {
    pub(super) list: Vec<Region>,
    /// Region index per triangle, or [`NONE`].
    pub(super) region_of: Vec<u32>,
}

struct Grower<'a> {
    mesh: &'a Mesh,
    twin: &'a [u32],
    mark: Vec<u32>,
    stamp: u32,
}

impl Grower<'_> {
    /// Whether triangle `t` lies on the plane `(origin, normal)`: every vertex
    /// within the distance tolerance and the normal within its angular bound.
    fn fits(&self, t: usize, origin: V3, normal: V3) -> Result<bool, MeshBrepError> {
        if dot(normal, *self.mesh.normal.slot(t)?) < *self.mesh.min_cos.slot(t)? {
            return Ok(false);
        }
        for &vertex in self.mesh.tris.slot(t)? {
            let offset = dot(normal, sub(*self.mesh.pos.slot(to_usize(vertex)?)?, origin));
            if offset.abs() > PLANE_DISTANCE_TOLERANCE_MM {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Collect the unassigned triangles reachable from `start` across paired
    /// edges that all fit the plane. `start` is accepted without a test.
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
        self.stamp += 1;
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
                let neighbour = *self.twin.slot(3 * t + k)?;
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
    /// Replace each listed region by one region per triangle. The first
    /// triangle keeps the region's index.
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

/// Maximum re-growth attempts from a larger neighbour before keeping the seed
/// as its own region so a curved chain cannot trigger quadratic regrowth.
// resource-cap: MAX_SEED_REGROWS = 4
const MAX_SEED_REGROWS: usize = 8;

/// Partition the triangles into planar regions.
///
/// Seeds are taken in triangle order. A first growth uses the seed's plane to
/// find the region's largest triangle; when that is not the seed, the region
/// is grown again from the largest triangle's plane, which is better
/// conditioned than a sliver's. Every triangle is tested against the region
/// plane itself, never against its neighbour, so a finely tessellated
/// cylinder cannot drift into one region. After `MAX_SEED_REGROWS` misses on
/// one seed, the seed becomes its own single-triangle region.
pub(super) fn build(mesh: &Mesh, twin: &[u32]) -> Result<Regions, MeshBrepError> {
    let count = mesh.tris.len();
    let mut grower = Grower {
        mesh,
        twin,
        mark: (0..count).map(|_| 0).collect(),
        stamp: 0,
    };
    let mut regions = Regions {
        list: Vec::new(),
        region_of: (0..count).map(|_| NONE).collect(),
    };
    for seed in 0..count {
        let mut retries = 0_usize;
        // The seed stays unassigned when it misses the plane of the largest
        // triangle of its first growth; the next round then excludes the
        // triangles taken, so each round makes progress.
        while *regions.region_of.slot(seed)? == NONE {
            if retries >= MAX_SEED_REGROWS {
                let index = to_u32(regions.list.len())?;
                *regions.region_of.slot_mut(seed)? = index;
                regions.list.push(Region {
                    origin: centroid(mesh, seed)?,
                    normal: *mesh.normal.slot(seed)?,
                });
                break;
            }
            grow_region(&mut grower, &mut regions, seed)?;
            retries += 1;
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
    });
    Ok(())
}
