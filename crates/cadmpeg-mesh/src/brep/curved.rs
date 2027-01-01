// SPDX-License-Identifier: Apache-2.0
//! Curved faces from plane regions.
//!
//! A tessellated cylinder, cone, sphere or torus is a patch of plane regions
//! that meet at small angles and have every vertex on the surface. A patch
//! becomes a curved face where the vertices lie on it much more closely than
//! the triangles do, so that a coarse approximation is not taken for a
//! surface.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_ir::math::array::{cross, distance, dot, norm, scale, segment_distance, sub};

use super::geom::{to_u32, to_usize, Slot, NONE, V3};
use super::mesh::Mesh;
use super::regions::{Region, Regions};
use super::shape::{about, cone, cylinder, perpendicular, revolved, sphere, unit, Shape};
use super::MeshBrepError;

/// Farthest distance of a vertex from its curved face.
pub(super) const FIT_TOLERANCE_MM: f64 = 0.002;

/// Greatest vertex distance as a share of the distance between the surface
/// and the triangles.
const FIT_TO_SAG: f64 = 0.15;

/// Cosine of the greatest angle between neighbours of one patch (26 degrees).
const SMOOTH_COS: f64 = 0.898_8;

/// Cosine of the greatest angle between a triangle and the surface.
const NORMAL_COS: f64 = 0.93;

/// Greatest difference between the turn from facet to facet and the turn of
/// the surface, as a share of the first.
const TURN_ERROR_SHARE: f64 = 0.6;

/// Greatest share of one facet in the area of a patch.
const FACET_AREA_SHARE: f64 = 0.6;

/// Fewest points of a cone whose axis is no axis of another patch.
const FREE_CONE_POINTS: usize = 10;

/// Cosine of the greatest angle between a facet and the surface at one of its
/// vertices (30 degrees).
const VERTEX_COS: f64 = 0.866;

/// Most failed large patches around a facet before no more are tried.
// resource-cap: MAX_MISSES = 4
const MAX_MISSES: u8 = 2;

/// The noise of coordinates near the origin.
const LEAST_NOISE_MM: f64 = 1.0e-6;
/// Two axes are one within this angle and distance.
const SAME_AXIS_COS: f64 = 0.999_999_999;
const SAME_AXIS_MM: f64 = 1.0e-3;

/// Farthest vertex from an exact shape as a multiple of the noise.
const EXACT_NOISE: f64 = 2.0;

/// A triangle this near to the tip of a cone needs a corner there.
const TIP_CLEARANCE_MM: f64 = 2.0 * FIT_TOLERANCE_MM;

/// The passes over all facets: the fewest facets of a patch, and whether it
/// must be exact.
const PASSES: [(usize, bool); 4] = [
    (LARGE_PATCH, true),
    (LARGE_PATCH, false),
    (MIN_PATCH, true),
    (MIN_PATCH, false),
];

/// Fewest plane regions of a patch.
const MIN_PATCH: usize = 3;

/// Fewest plane regions of a patch that is taken before smaller ones.
const LARGE_PATCH: usize = 8;

/// Most vertices that a fit reads.
const FIT_SAMPLES: usize = 150;

const GROWTH_ROUNDS: usize = 4;

const NEIGHBOUR_PAIRS: usize = 6;

/// Most pairs of neighbours that a search about known axes starts from.
const TURNED_PAIRS: usize = 3;

/// Least angle between the two seams of a full turn.
const MIN_SEAM_ANGLE: f64 = 1.0;

struct Facet {
    normal: V3,
    middle: V3,
    vertices: Vec<u32>,
    triangles: Vec<u32>,
    smooth: Vec<usize>,
    /// Angle that noise can turn the normal by.
    slack: f64,
    area: f64,
}

struct Patch {
    shape: Shape,
    /// Whether every vertex is on the shape within the noise of the file.
    exact: bool,
    members: BTreeSet<usize>,
}

impl Patch {
    /// The order of patches for one facet. An exact shape is better than a
    /// larger one that is only near.
    fn rank(&self) -> (bool, usize) {
        (self.exact, self.members.len())
    }
}

pub(super) struct Curved<'a> {
    mesh: &'a Mesh,
    /// The plane region of each triangle before the merge.
    plane_of: Vec<u32>,
    facets: Vec<Facet>,
    taken: Vec<bool>,
    /// The count of triangles around each vertex.
    around: Vec<u32>,
    /// The count of large patches around each facet that were no surface.
    misses: Vec<Cell<u8>>,
    noise: f64,
}

/// Whether `point` is on the triangle of `corners`, and not at a corner.
fn holds_inside(corners: [V3; 3], point: V3) -> bool {
    if corners
        .iter()
        .any(|&corner| distance(corner, point) <= TIP_CLEARANCE_MM)
    {
        return false;
    }
    let [a, b, c] = corners;
    let sides = [(a, b), (b, c), (c, a)];
    if sides
        .iter()
        .any(|&(from, to)| segment_distance(point, from, to) <= TIP_CLEARANCE_MM)
    {
        return true;
    }
    let Some(normal) = unit(cross(sub(b, a), sub(c, a))) else {
        return false;
    };
    dot(sub(point, a), normal).abs() <= TIP_CLEARANCE_MM
        && sides
            .iter()
            .all(|&(from, to)| dot(cross(sub(to, from), sub(point, from)), normal) > 0.0)
}

impl<'a> Curved<'a> {
    pub(super) fn new(
        mesh: &'a Mesh,
        twin: &[u32],
        merged: &Regions,
    ) -> Result<Self, MeshBrepError> {
        let extent = mesh
            .pos
            .iter()
            .flatten()
            .fold(0.0_f64, |far, c| far.max(c.abs()));
        let noise = LEAST_NOISE_MM + 4.0 * f64::from(f32::EPSILON) * extent;
        // The regions of the model join a strip of one surface with slivers of
        // the next one.
        let regions = super::regions::build_within(mesh, twin, noise)?;
        let mut facets: Vec<Facet> = regions
            .list
            .iter()
            .map(|region| Facet {
                normal: region.normal,
                middle: region.origin,
                vertices: Vec::new(),
                triangles: Vec::new(),
                smooth: Vec::new(),
                slack: 0.0,
                area: 0.0,
            })
            .collect();
        for (t, &region) in regions.region_of.iter().enumerate() {
            let facet = facets.slot_mut(to_usize(region)?)?;
            facet.triangles.push(to_u32(t)?);
            facet.vertices.extend(mesh.tris.slot(t)?);
        }
        for facet in &mut facets {
            facet.vertices.sort_unstable();
            facet.vertices.dedup();
            let mut sum = [0.0; 3];
            let mut weight = 0.0;
            for &t in &facet.triangles {
                let t = to_usize(t)?;
                let area = *mesh.area.slot(t)?;
                weight += area;
                for &v in mesh.tris.slot(t)? {
                    let p = mesh.pos.slot(to_usize(v)?)?;
                    for (total, c) in sum.iter_mut().zip(p) {
                        *total += area * c / 3.0;
                    }
                }
            }
            facet.area = weight;
            if weight > 0.0 {
                facet.middle = sum.map(|c| c / weight);
                let mut reach = 0.0_f64;
                for &v in &facet.vertices {
                    let p = *mesh.pos.slot(to_usize(v)?)?;
                    reach = reach.max(norm(sub(p, facet.middle)));
                }
                facet.slack = 4.0 * noise * reach / weight;
            }
        }
        let mut pairs = BTreeSet::new();
        for (he, &other) in twin.iter().enumerate() {
            if other == NONE {
                continue;
            }
            let a = to_usize(*regions.region_of.slot(he / 3)?)?;
            let b = to_usize(*regions.region_of.slot(to_usize(other)? / 3)?)?;
            if a != b && dot(facets.slot(a)?.normal, facets.slot(b)?.normal) > SMOOTH_COS {
                pairs.insert((a, b));
            }
        }
        for (a, b) in pairs {
            facets.slot_mut(a)?.smooth.push(b);
        }
        // The first pairs of neighbours are tried, and slivers tell least.
        let areas: Vec<f64> = facets.iter().map(|facet| facet.area).collect();
        for facet in &mut facets {
            facet
                .smooth
                .sort_by(|&a, &b| areas[b].total_cmp(&areas[a]).then(a.cmp(&b)));
        }
        let mut around = vec![0_u32; mesh.pos.len()];
        for &v in mesh.tris.iter().flatten() {
            let count = around.slot_mut(to_usize(v)?)?;
            *count = count
                .checked_add(1)
                .ok_or(MeshBrepError::Internal("triangle count overflow"))?;
        }
        Ok(Self {
            mesh,
            around,
            misses: vec![Cell::new(0); facets.len()],
            plane_of: merged.region_of.clone(),
            taken: vec![false; facets.len()],
            facets,
            noise,
        })
    }

    fn points<'f>(&self, facets: impl Iterator<Item = &'f usize>) -> Vec<V3> {
        let vertices: BTreeSet<u32> = facets
            .flat_map(|&facet| self.facets[facet].vertices.iter().copied())
            .collect();
        vertices
            .into_iter()
            .filter_map(|v| self.mesh.pos.get(usize::try_from(v).ok()?).copied())
            .collect()
    }

    /// The side of the surface that the triangles of `facet` face, where they
    /// lie along it.
    fn side(&self, shape: &Shape, facet: usize) -> Option<f64> {
        let facet = &self.facets[facet];
        let along = dot(shape.normal(facet.middle)?, facet.normal);
        (along.abs() > NORMAL_COS).then(|| along.signum())
    }

    fn holds(&self, shape: &Shape, facet: usize, side: f64, allowed: f64) -> bool {
        self.side(shape, facet) == Some(side)
            && self.facets[facet].vertices.iter().all(|&v| {
                usize::try_from(v)
                    .ok()
                    .and_then(|v| self.mesh.pos.get(v))
                    .is_some_and(|&p| {
                        shape.distance(p).abs() <= allowed
                            && shape.normal(p).is_none_or(|normal| {
                                side * dot(normal, self.facets[facet].normal) > VERTEX_COS
                            })
                    })
            })
            && !self.crosses_tip(shape, facet)
    }

    /// Whether `facet` holds the tip of a cone at a place without a corner. A
    /// face on a cone has no direction at the tip, so its boundary must stop
    /// there or stay away from it.
    fn crosses_tip(&self, shape: &Shape, facet: usize) -> bool {
        let Shape::Cone { apex, .. } = *shape else {
            return false;
        };
        self.facets[facet]
            .triangles
            .iter()
            .filter_map(|&t| self.mesh.tris.get(usize::try_from(t).ok()?))
            .filter_map(|triangle| {
                let [a, b, c] = triangle.map(|v| {
                    let place = usize::try_from(v).ok()?;
                    self.mesh.pos.get(place).copied()
                });
                Some([a?, b?, c?])
            })
            .any(|corners| holds_inside(corners, apex))
    }

    /// Whether neighbours of `members` turn against each other as much as
    /// `shape` turns between them. Vertices alone also fit surfaces that cross
    /// the triangles.
    fn follows(&self, shape: &Shape, members: &BTreeSet<usize>) -> bool {
        let (mut wrong, mut whole) = (0.0, 0.0);
        for &index in members {
            let facet = &self.facets[index];
            let Some(here) = shape.normal(facet.middle) else {
                continue;
            };
            let side = dot(here, facet.normal).signum();
            for &other in &facet.smooth {
                if other < index || !members.contains(&other) {
                    continue;
                }
                let other = &self.facets[other];
                let Some(there) = shape.normal(other.middle) else {
                    continue;
                };
                let turn = sub(other.normal, facet.normal);
                let expected = scale(sub(there, here), side);
                let weight = facet.area.min(other.area);
                let slack = facet.slack + other.slack;
                wrong += weight * (norm(sub(turn, expected)) - slack).max(0.0);
                whole += weight * norm(turn);
            }
        }
        wrong <= TURN_ERROR_SHARE * whole
    }

    /// Whether the vertices of `members` lie on `shape` much more closely than
    /// their triangles.
    fn tight(&self, shape: &Shape, members: &BTreeSet<usize>, points: &[V3]) -> bool {
        let mut sags: Vec<f64> = members
            .iter()
            .map(|&facet| shape.distance(self.facets[facet].middle).abs())
            .collect();
        sags.sort_by(f64::total_cmp);
        let sag = sags[sags.len() / 2];
        shape.worst(points) <= (FIT_TO_SAG * sag).max(self.noise).min(FIT_TOLERANCE_MM)
            && sag > 2.0 * self.noise
            && self.follows(shape, members)
    }

    /// Whether `members` give more conditions than `shape` has values. A ring
    /// of triangles lies on many spheres and tori, and a few points lie on a
    /// cone with a free axis. One ring around a single vertex lies on a sphere and
    /// on a cone.
    fn determined(&self, shape: &Shape, members: &BTreeSet<usize>, count: usize) -> bool {
        let whole: f64 = members.iter().map(|&f| self.facets[f].area).sum();
        if members
            .iter()
            .any(|&f| self.facets[f].area > FACET_AREA_SHARE * whole)
        {
            return false;
        }
        if matches!(shape, Shape::Cone { half_angle, .. } if *half_angle > FLATTEST_CONE) {
            return false;
        }
        let (least, inner) = match shape {
            Shape::Plane { .. } => (0, 0),
            Shape::Cylinder { .. } | Shape::Cone { .. } => (8, 0),
            Shape::Sphere { .. } => (7, 2),
            Shape::Torus { .. } => (12, 1),
        };
        count >= least && self.inner_vertices(members, inner) == inner
    }

    /// The count, up to `most`, of vertices with all their triangles in `members`.
    fn inner_vertices(&self, members: &BTreeSet<usize>, most: usize) -> usize {
        let mut met: HashMap<u32, u32> = HashMap::new();
        members
            .iter()
            .flat_map(|&facet| &self.facets[facet].triangles)
            .filter_map(|&t| self.mesh.tris.get(usize::try_from(t).ok()?))
            .flatten()
            .filter(|&&v| {
                let count = met.entry(v).or_insert(0);
                let Some(more) = count.checked_add(1) else {
                    return false;
                };
                *count = more;
                usize::try_from(v)
                    .ok()
                    .and_then(|v| self.around.get(v))
                    .is_some_and(|whole| whole == count)
            })
            .take(most)
            .count()
    }

    /// The patch of `shape` around `start`. Points within the noise come
    /// first, because a wider tolerance also takes triangles of the next
    /// surface, and the shape follows them.
    fn grown(&self, start: usize, shape: Shape) -> Option<Patch> {
        self.reached(start, shape, EXACT_NOISE * self.noise, &mut BTreeSet::new())
            .or_else(|| {
                let misses = self.misses.get(start)?;
                (misses.get() < MAX_MISSES)
                    .then(|| {
                        let mut reached = BTreeSet::new();
                        let patch = self.reached(start, shape, FIT_TOLERANCE_MM, &mut reached);
                        if patch.is_none() && reached.len() >= LARGE_PATCH {
                            for misses in reached.iter().filter_map(|&f| self.misses.get(f)) {
                                let more = misses.get().checked_add(1);
                                misses.set(more.map_or(MAX_MISSES, |more| more.min(MAX_MISSES)));
                            }
                        }
                        patch
                    })
                    .flatten()
            })
    }

    /// The patch of `shape` around `start` with points within `allowed`, and
    /// the facets that the growth met in `members`.
    fn reached(
        &self,
        start: usize,
        shape: Shape,
        allowed: f64,
        members: &mut BTreeSet<usize>,
    ) -> Option<Patch> {
        let side = self.side(&shape, start)?;
        let mut shape = shape;
        for _ in 0..GROWTH_ROUNDS {
            let mut found = BTreeSet::from([start]);
            let mut pending = vec![start];
            while let Some(facet) = pending.pop() {
                for &next in &self.facets[facet].smooth {
                    if !self.taken[next]
                        && !found.contains(&next)
                        && self.holds(&shape, next, side, allowed)
                    {
                        found.insert(next);
                        pending.push(next);
                    }
                }
            }
            if found == *members {
                break;
            }
            if found.len() < members.len() {
                return None;
            }
            *members = found;
            if members.len() >= LARGE_PATCH && !self.follows(&shape, members) {
                return None;
            }
            let points = self.points(members.iter());
            let stride = points.len().div_ceil(FIT_SAMPLES);
            let samples: Vec<V3> = points.into_iter().step_by(stride.max(1)).collect();
            shape = shape.refined(&samples);
        }
        if members.len() < MIN_PATCH {
            return None;
        }
        self.checked(start, shape, members.clone())
    }

    /// The patch of `members`, where `shape` is their surface.
    fn checked(&self, start: usize, shape: Shape, members: BTreeSet<usize>) -> Option<Patch> {
        let side = self.side(&shape, start)?;
        let points = self.points(members.iter());
        let shape = shape.rounded(&points, self.noise);
        (self.determined(&shape, &members, points.len())
            && self.tight(&shape, &members, &points)
            && members
                .iter()
                .all(|&facet| self.holds(&shape, facet, side, FIT_TOLERANCE_MM)))
        .then(|| Patch {
            shape,
            exact: shape.worst(&points) <= EXACT_NOISE * self.noise,
            members,
        })
    }

    /// The largest patch that starts at three neighbouring regions around
    /// `middle`.
    fn seeded(&self, middle: usize) -> Option<Patch> {
        let free: Vec<usize> = self.facets[middle]
            .smooth
            .iter()
            .copied()
            .filter(|&facet| !self.taken[facet])
            .collect();
        let mut best: Option<Patch> = None;
        let pairs = free
            .iter()
            .enumerate()
            .flat_map(|(index, &a)| free.iter().skip(index).skip(1).map(move |&c| (a, c)));
        for (a, c) in pairs.take(NEIGHBOUR_PAIRS) {
            let seed = BTreeSet::from([a, middle, c]);
            let points = self.points(seed.iter());
            let planes = [a, middle, c].map(|f| (self.facets[f].middle, self.facets[f].normal));
            let [na, nb, nc] = planes.map(|(_, normal)| normal);
            let straight = unit(cross(na, nc))
                .or_else(|| unit(cross(na, nb)))
                .and_then(|axis| cylinder(axis, &points));
            let on_planes = [a, middle, c].map(|f| {
                let first = self.facets[f].vertices.first().copied();
                let point = first
                    .and_then(|v| usize::try_from(v).ok())
                    .and_then(|v| self.mesh.pos.get(v))
                    .copied()
                    .unwrap_or(self.facets[f].middle);
                (point, self.facets[f].normal)
            });
            for guess in [straight, cone(on_planes, &points), sphere(&points)]
                .into_iter()
                .flatten()
            {
                let shape = guess.refined(&points);
                if !self.tight(&shape, &seed, &points) {
                    continue;
                }
                if let Some(patch) = self.grown(middle, shape).filter(|patch| {
                    !matches!(patch.shape, Shape::Cone { .. })
                        || self.points(patch.members.iter()).len() >= FREE_CONE_POINTS
                }) {
                    let exact = patch.exact;
                    if best.as_ref().is_none_or(|b| b.rank() < patch.rank()) {
                        best = Some(patch);
                    }
                    if exact {
                        return best;
                    }
                }
            }
        }
        best
    }

    /// The largest patch around `middle` that turns about one of `axes`.
    fn turned(&self, middle: usize, axes: &[(V3, V3)]) -> Option<Patch> {
        let free: Vec<usize> = self.facets[middle]
            .smooth
            .iter()
            .copied()
            .filter(|&facet| !self.taken[facet])
            .collect();
        let mut seeds = Vec::new();
        for (index, &a) in free.iter().enumerate() {
            for &c in free.iter().skip(index).skip(1) {
                if seeds.len() < TURNED_PAIRS {
                    seeds.push(BTreeSet::from([a, middle, c]));
                }
            }
        }
        seeds
            .iter()
            .flat_map(|seed| {
                let points = self.points(seed.iter());
                axes.iter()
                    .filter_map(|&(origin, axis)| revolved(origin, axis, &points, FIT_TOLERANCE_MM))
                    .filter(|shape| self.tight(shape, seed, &points))
                    .collect::<Vec<Shape>>()
            })
            .filter_map(|shape| self.grown(middle, shape))
            .max_by_key(Patch::rank)
    }

    /// The patch, or a larger one around `middle` with the same axis. Each ring
    /// of a torus is a cone of its own.
    fn widened(&self, patch: Patch, middle: usize) -> Patch {
        let Some(axis) = patch.shape.axis() else {
            return patch;
        };
        let wide = std::iter::once(&middle)
            .chain(&self.facets[middle].smooth)
            .filter(|&&facet| !self.taken[facet])
            .filter_map(|&facet| self.turned(facet, &[axis]))
            .filter(|wide| wide.members.contains(&middle))
            .max_by_key(Patch::rank);
        match wide {
            Some(wide) if wide.rank() > patch.rank() => wide,
            _ => patch,
        }
    }

    fn take(&mut self, patches: &mut Vec<Patch>, patch: Patch) {
        for &facet in &patch.members {
            self.taken[facet] = true;
        }
        patches.push(patch);
    }

    fn patches(&mut self) -> Vec<Patch> {
        let mut patches: Vec<Patch> = Vec::new();
        let mut small: Vec<Option<Patch>> = Vec::new();
        small.resize_with(self.facets.len(), || None);
        // The patches about known axes, and the count of patches whose axes
        // were tried.
        let mut about_axis: Vec<Option<Patch>> = Vec::new();
        about_axis.resize_with(self.facets.len(), || None);
        let mut tried = vec![0; self.facets.len()];
        let mut near: Vec<(f64, usize)> = Vec::new();
        for (pass, (least, exact)) in PASSES.into_iter().enumerate() {
            for (middle, kept) in small.iter_mut().enumerate() {
                if self.taken[middle] || self.facets[middle].smooth.len() < 2 {
                    continue;
                }
                let found = if pass == 0 {
                    self.seeded(middle).map(|patch| self.widened(patch, middle))
                } else {
                    match kept.take() {
                        Some(patch) if patch.members.iter().any(|&facet| self.taken[facet]) => {
                            self.seeded(middle).map(|patch| self.widened(patch, middle))
                        }
                        found => found,
                    }
                };
                match found {
                    Some(patch) if patch.members.len() >= least && patch.exact >= exact => {
                        self.take(&mut patches, patch);
                    }
                    found => *kept = found,
                }
            }
            loop {
                let known = patches.len();
                // The axes, each with the first patch that has it.
                let mut axes: Vec<(V3, V3, usize)> = Vec::new();
                for (index, (origin, axis)) in patches
                    .iter()
                    .enumerate()
                    .filter_map(|(index, p)| Some((index, p.shape.axis()?)))
                {
                    let same = axes.iter().any(|&(o, a, _)| {
                        dot(a, axis).abs() > SAME_AXIS_COS
                            && norm(about(origin, o, a).1) < SAME_AXIS_MM
                    });
                    if !same {
                        axes.push((origin, axis, index));
                    }
                }
                for middle in 0..self.facets.len() {
                    if self.taken[middle] || self.facets[middle].smooth.len() < 2 {
                        continue;
                    }
                    let place = self.facets[middle].middle;
                    near.clear();
                    near.extend(
                        axes.iter().enumerate().map(|(at, &(origin, axis, _))| {
                            (norm(about(place, origin, axis).1), at)
                        }),
                    );
                    let order = |a: &(f64, usize), b: &(f64, usize)| {
                        a.0.total_cmp(&b.0).then(a.1.cmp(&b.1))
                    };
                    if near.len() > NEAREST_AXES {
                        near.select_nth_unstable_by(NEAREST_AXES, order);
                        near.truncate(NEAREST_AXES);
                    }
                    near.sort_by(order);
                    let nearest: Vec<(V3, V3)> = near
                        .iter()
                        .map(|&(_, at)| axes[at])
                        .filter(|(_, _, index)| *index >= tried[middle])
                        .map(|(origin, axis, _)| (origin, axis))
                        .collect();
                    tried[middle] = known;
                    let before = about_axis[middle]
                        .take()
                        .filter(|patch| patch.members.iter().all(|&facet| !self.taken[facet]));
                    let found = before
                        .into_iter()
                        .chain(self.turned(middle, &nearest))
                        .max_by_key(Patch::rank);
                    match found {
                        Some(patch) if patch.members.len() >= least && patch.exact >= exact => {
                            self.take(&mut patches, patch);
                        }
                        found => about_axis[middle] = found,
                    }
                }
                if patches.len() == known {
                    break;
                }
            }
        }
        self.settle(patches)
    }

    fn triangles(&self, patch: &Patch) -> Vec<u32> {
        patch
            .members
            .iter()
            .flat_map(|&facet| self.facets[facet].triangles.iter().copied())
            .collect()
    }

    /// Gives each curved patch a region of its own, and a patch that closes
    /// around its axis two. Returns the vertices where a sphere meets its axis.
    pub(super) fn apply(&mut self, regions: &mut Regions) -> Result<Vec<u32>, MeshBrepError> {
        let mut poles = Vec::new();
        for patch in self.patches() {
            let triangles = self.triangles(&patch);
            let start = patch.members.first().copied().unwrap_or(0);
            let Some(side) = self.side(&patch.shape, start) else {
                continue;
            };
            let (halves, axis) = match self.turn(&patch.shape, &triangles)? {
                Turn::Open => (vec![triangles], None),
                Turn::Closed([a, b], pole, axis) => {
                    poles.extend(pole);
                    (vec![a, b], Some(axis))
                }
                Turn::NoSeam => continue,
            };
            for half in halves {
                let index = to_u32(regions.list.len())?;
                for &t in &half {
                    *regions.region_of.slot_mut(to_usize(t)?)? = index;
                }
                regions.list.push(Region {
                    origin: self.facets[start].middle,
                    normal: self.facets[start].normal,
                    shape: Some((patch.shape, side)),
                    frame: self.frame(&patch.shape, axis, &half)?,
                });
            }
        }
        Ok(poles)
    }

    /// The axis and the reference direction for a face of `triangles`: the
    /// reference direction points away from the face. A sphere without an axis
    /// turns about one across the direction of the face.
    fn frame(
        &self,
        shape: &Shape,
        axis: Option<V3>,
        triangles: &[u32],
    ) -> Result<Option<(V3, V3)>, MeshBrepError> {
        let (origin, axis) = match (shape.axis(), *shape) {
            (Some((origin, axis)), _) => (origin, Some(axis)),
            (None, Shape::Sphere { center, .. }) => (center, axis),
            _ => return Ok(None),
        };
        let toward = self.toward(origin, triangles)?;
        let axis = match (axis, unit(toward)) {
            (Some(axis), _) => axis,
            (None, Some(toward)) => perpendicular(toward),
            (None, None) => [0.0, 0.0, 1.0],
        };
        let reference = unit(about(toward, [0.0; 3], axis).1)
            .map_or_else(|| perpendicular(axis), |v| v.map(|c| -c));
        Ok(Some((axis, reference)))
    }

    /// The sum of the directions from `origin` to `triangles`, by area.
    fn toward(&self, origin: V3, triangles: &[u32]) -> Result<V3, MeshBrepError> {
        let mut toward = [0.0; 3];
        for &t in triangles {
            let t = to_usize(t)?;
            let area = *self.mesh.area.slot(t)?;
            for &v in self.mesh.tris.slot(t)? {
                let offset = sub(*self.mesh.pos.slot(to_usize(v)?)?, origin);
                for (total, c) in toward.iter_mut().zip(offset) {
                    *total += area * c;
                }
            }
        }
        Ok(toward)
    }

    /// Whether `triangles` are a cap of the sphere about `center` that stays
    /// clear of the poles of each axis across its direction.
    fn is_cap(&self, center: V3, triangles: &[u32]) -> Result<bool, MeshBrepError> {
        let Some(toward) = unit(self.toward(center, triangles)?) else {
            return Ok(false);
        };
        for &t in triangles {
            for &v in self.mesh.tris.slot(to_usize(t)?)? {
                let offset = unit(sub(*self.mesh.pos.slot(to_usize(v)?)?, center));
                if offset.is_none_or(|offset| dot(offset, toward) < CAP_COSINE) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Returns the triangles of the regions `undone`, in ascending order, to
    /// their plane regions.
    pub(super) fn undo(&self, regions: &mut Regions, undone: &[u32]) {
        for (region, &plane) in regions.region_of.iter_mut().zip(&self.plane_of) {
            if undone.binary_search(region).is_ok() {
                *region = plane;
            }
        }
    }

    fn turn(&self, shape: &Shape, triangles: &[u32]) -> Result<Turn, MeshBrepError> {
        let axes = match shape.axis() {
            Some(axis) => vec![axis],
            None => {
                let Shape::Sphere { center, .. } = *shape else {
                    return Ok(Turn::Open);
                };
                if self.is_cap(center, triangles)? {
                    return Ok(Turn::Open);
                }
                [[0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]]
                    .map(|axis| (center, axis))
                    .to_vec()
            }
        };
        let sphere = shape.axis().is_none();
        let mut best = Turn::Open;
        let mut best_length = 0.0;
        for (origin, axis) in axes {
            let right = perpendicular(axis);
            let up = cross(axis, right);
            let angle = |p: V3| {
                let offset = about(p, origin, axis).1;
                (norm(offset) > FIT_TOLERANCE_MM).then(|| dot(offset, up).atan2(dot(offset, right)))
            };
            let mut angles = Vec::new();
            let mut meridians: BTreeMap<i64, (f64, f64)> = BTreeMap::new();
            let mut pole = BTreeSet::new();
            for &t in triangles {
                let corners = *self.mesh.tris.slot(to_usize(t)?)?;
                let mut at = [([0.0; 3], None); 3];
                for (slot, v) in at.iter_mut().zip(corners) {
                    let p = *self.mesh.pos.slot(to_usize(v)?)?;
                    let turned = angle(p);
                    if turned.is_none() {
                        pole.insert(v);
                    }
                    angles.extend(turned);
                    *slot = (p, turned);
                }
                for (from, to) in [(0, 1), (1, 2), (2, 0)] {
                    let ((start, turned), (end, turned_end)) = (at[from], at[to]);
                    let Some(place) = turned.or(turned_end) else {
                        continue;
                    };
                    let reach =
                        norm(about(start, origin, axis).1).max(norm(about(end, origin, axis).1));
                    if turn_between(place, turned_end.unwrap_or(place)).abs() * reach
                        < 2.0 * FIT_TOLERANCE_MM
                    {
                        let bucket = bucket_of(place);
                        let entry = meridians.entry(bucket).or_insert((place, 0.0));
                        entry.1 += norm(sub(start, end));
                    }
                }
            }
            angles.sort_by(f64::total_cmp);
            let gap = angles
                .windows(2)
                .map(|pair| pair[1] - pair[0])
                .chain(
                    angles
                        .first()
                        .zip(angles.last())
                        .map(|(first, last)| first + std::f64::consts::TAU - last),
                )
                .fold(0.0, f64::max);
            if gap > std::f64::consts::FRAC_PI_6 {
                if sphere {
                    continue;
                }
                return Ok(Turn::Open);
            }
            let longest = meridians.values().map(|m| m.1).fold(0.0, f64::max);
            let full: Vec<f64> = meridians
                .values()
                .filter(|m| m.1 > 0.99 * longest)
                .map(|m| m.0)
                .collect();
            let Some(&first) = full.first() else {
                if sphere {
                    continue;
                }
                return Ok(Turn::NoSeam);
            };
            let Some((opening, second)) = full
                .iter()
                .map(|&a| (turn_between(first, a).abs(), a))
                .max_by(|a, b| a.0.total_cmp(&b.0))
            else {
                continue;
            };
            if opening < MIN_SEAM_ANGLE {
                if sphere {
                    continue;
                }
                return Ok(Turn::NoSeam);
            }
            if longest <= best_length {
                continue;
            }
            best_length = longest;
            let end = (second - first).rem_euclid(std::f64::consts::TAU);
            let mut halves = [Vec::new(), Vec::new()];
            for &t in triangles {
                let mut middle = [0.0; 3];
                for &v in self.mesh.tris.slot(to_usize(t)?)? {
                    let p = self.mesh.pos.slot(to_usize(v)?)?;
                    for (total, c) in middle.iter_mut().zip(p) {
                        *total += c / 3.0;
                    }
                }
                let place = angle(middle).unwrap_or(first);
                let within = (place - first).rem_euclid(std::f64::consts::TAU) < end;
                halves[usize::from(!within)].push(t);
            }
            best = if halves.iter().any(Vec::is_empty) {
                Turn::NoSeam
            } else {
                Turn::Closed(halves, pole.into_iter().collect(), axis)
            };
        }
        if sphere && best_length == 0.0 {
            // A sphere patch that closes around no axis with meridians in the
            // mesh has at most one boundary.
            return Ok(Turn::Open);
        }
        Ok(best)
    }
}

const NEAREST_AXES: usize = 8;
/// The greatest half angle of a cone, 2 degrees from a plane. Noise in a plane
/// gives flatter ones.
const FLATTEST_CONE: f64 = 88.0 * std::f64::consts::PI / 180.0;
/// The least cosine of the angle between the direction of a sphere cap and its
/// points. A cap within it needs no seam.
const CAP_COSINE: f64 = 0.2;

enum Turn {
    /// The patch leaves a gap around its axis.
    Open,
    /// The two halves of a patch that closes around its axis, the
    /// vertices on the axis, and the axis.
    Closed([Vec<u32>; 2], Vec<u32>, V3),
    /// The patch closes, and the mesh has no line to split it at.
    NoSeam,
}

/// The angle from `a` to `b` in `(-PI, PI]`.
pub(super) fn turn_between(a: f64, b: f64) -> f64 {
    let turn = (b - a).rem_euclid(std::f64::consts::TAU);
    if turn > std::f64::consts::PI {
        turn - std::f64::consts::TAU
    } else {
        turn
    }
}

fn bucket_of(angle: f64) -> i64 {
    let bucket = (angle.rem_euclid(std::f64::consts::TAU) * 1.0e4).round();
    cadmpeg_core::convert::truncate_f64_to_i64(bucket).unwrap_or(0) % 62_832
}

mod settle;
#[cfg(test)]
mod tests;
