// SPDX-License-Identifier: Apache-2.0
//! Refinement of a parameter-plane triangulation until it lies within the
//! chordal and normal-angle limits of the surface.
//!
//! A triangle that misses a limit splits its worst interior edge, together
//! with the triangle across it, or gains a vertex at its centroid when that
//! is worse or every edge is a face boundary. Boundary edges never split, so
//! the faces on both sides of an edge keep the same boundary points.

use cadmpeg_ir::index::FastBuildHasher;
use cadmpeg_ir::math::portable::Portable;
use std::collections::{HashMap, VecDeque};

use cadmpeg_ir::math::{Point3, Vector3};

use crate::count::{ceil_count, cmp_ranked, SPLIT_RATIO};
use crate::face::Refusal;
use crate::plane::{centroid3, cross2, distance, dot, mid3, midpoint, sub, Uv};
use crate::surface::Carrier;

/// Ratio of a triangle's parameter area to the domain area below which it
/// is not refined.
const SMALLEST_AREA_RATIO: f64 = 1e-14;
/// Passes of the edge-flip sweep.
const FLIP_PASSES: usize = 32;
/// Sine of the angle by which two opposite angles must pass a half turn
/// before their edge flips. The angle is `1e-9` radians, whose sine rounds
/// to the same `f64`.
const FLIP_SLACK_SINE: f64 = 1e-9;
/// Triangles one point-location walk crosses before it scans the mesh.
const WALK_STEPS: usize = 4096;
/// Flips one inserted vertex may cause.
const LEGALIZE_STEPS: usize = 4096;
/// Samples per parameter of the curvature that sets a face's anisotropy.
const ANISOTROPY_SAMPLES: u8 = 2;
/// Ratio of a partial derivative's smallest length on a face to its
/// largest above which the face's parameterization is regular.
const ANISOTROPY_REGULAR_RATIO: f64 = 1e-2;
/// Twice a triangle's area, as a share of its longest side squared, at or
/// below which its corners span no area in space.
const COLLAPSED_RATIO: f64 = 1e-9;
/// Smallest ratio of one metric scale to the other.
const METRIC_FLOOR: f64 = 1e-6;

/// A triangulated domain.
#[derive(Clone)]
pub(crate) struct Mesh {
    pub(crate) uv: Vec<Uv>,
    pub(crate) points: Vec<Point3>,
    /// Unit surface normals, where the surface has one.
    pub(crate) normals: Vec<Option<Vector3>>,
    /// The lengths of the two partial derivatives at each vertex: the
    /// metric in which flips judge angles.
    pub(crate) scales: Vec<[f64; 2]>,
    pub(crate) triangles: Vec<Tri>,
    /// The reciprocal of the length a triangle may span along each
    /// parameter within the chord and angle limits, relative to the
    /// shorter span. Flips judge angles in the surface metric stretched by
    /// it, so a direction the surface does not bend along keeps long
    /// triangles.
    pub(crate) anisotropy: [f64; 2],
}

fn key(a: usize, b: usize) -> (usize, usize) {
    (a.min(b), a.max(b))
}

const OPEN: u32 = u32::MAX;
const NON_MANIFOLD: u32 = OPEN - 1;

/// A side addresses the oriented edge v[k] -> v[k+1] of its triangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Side(u32);

impl Side {
    fn at(self) -> usize {
        usize::try_from(self.0 >> 2).unwrap_or_default()
    }
    fn slot(self) -> usize {
        usize::try_from(self.0 & 3).unwrap_or_default()
    }
    fn next(self) -> Self {
        Self((self.0 & !3) | (((self.0 & 3) + 1) % 3))
    }
    fn prev(self) -> Self {
        self.next().next()
    }
    fn first(at: usize) -> Result<Self, Refusal> {
        u32::try_from(at)
            .ok()
            .filter(|at| *at < NON_MANIFOLD >> 2)
            .map(|at| Self(at << 2))
            .ok_or_else(|| Refusal::new("too many triangles for mesh adjacency"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Tri {
    v: [u32; 3],
    adj: [u32; 3],
    fixed: u8,
    passed: u8,
    queued: u8,
    pending: bool,
}

impl Tri {
    fn new(v: [u32; 3]) -> Self {
        Self {
            v,
            adj: [OPEN; 3],
            fixed: 0,
            passed: 0,
            queued: 0,
            pending: false,
        }
    }

    pub(crate) fn corners(self) -> [usize; 3] {
        self.v.map(|v| usize::try_from(v).unwrap_or_default())
    }

    fn rotated(self, side: Side) -> [u32; 3] {
        [
            self.v[side.slot()],
            self.v[side.next().slot()],
            self.v[side.prev().slot()],
        ]
    }

    fn fixed(self, k: usize) -> bool {
        self.fixed & (1 << k) != 0 || self.adj[k] == NON_MANIFOLD
    }

    fn twin(self, k: usize) -> Option<Side> {
        (self.adj[k] < NON_MANIFOLD).then_some(Side(self.adj[k]))
    }
}

fn index(v: usize) -> Result<u32, Refusal> {
    u32::try_from(v).map_err(|_| Refusal::new("too many vertices for mesh adjacency"))
}

pub(crate) fn adjacency(
    triangles: Vec<[usize; 3]>,
    fixed: &[Option<usize>],
) -> Result<Vec<Tri>, Refusal> {
    let mut sides = HashMap::<_, Side, FastBuildHasher>::default();
    let mut tris = Vec::with_capacity(triangles.len());
    for [a, b, c] in triangles {
        let mut side = Side::first(tris.len())?;
        let mut tri = Tri::new([index(a)?, index(b)?, index(c)?]);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let k = side.slot();
            if fixed[from] == Some(to) || fixed[to] == Some(from) {
                tri.fixed |= 1 << k;
            }
            let first = *sides.entry(key(from, to)).or_insert(side);
            if first != side {
                if first.at() == tris.len() {
                    tri.adj[first.slot()] = NON_MANIFOLD;
                    tri.adj[k] = NON_MANIFOLD;
                } else {
                    let other: Tri = tris[first.at()];
                    if other.adj[first.slot()] == OPEN
                        && other.v[first.slot()] == tri.v[side.next().slot()]
                    {
                        tris[first.at()].adj[first.slot()] = side.0;
                        tri.adj[k] = first.0;
                    } else {
                        if let Some(old) = other.twin(first.slot()) {
                            if old.at() == tris.len() {
                                tri.adj[old.slot()] = NON_MANIFOLD;
                            } else {
                                tris[old.at()].adj[old.slot()] = NON_MANIFOLD;
                            }
                        }
                        tris[first.at()].adj[first.slot()] = NON_MANIFOLD;
                        tri.adj[k] = NON_MANIFOLD;
                    }
                }
            }
            side = side.next();
        }
        tris.push(tri);
    }
    Ok(tris)
}

pub(crate) struct Grid {
    low: Uv,
    step: Uv,
    lines: [usize; 2],
}

fn dist_sq(a: Point3, b: Point3) -> f64 {
    let d = sub(a, b);
    dot(d, d)
}

/// The cosine and the absolute sine of the angle at `at` between the rays
/// toward `from` and `to`, each times the product of the ray lengths.
fn corner([at, from, to]: [Uv; 3]) -> (f64, f64) {
    let first = [from[0] - at[0], from[1] - at[1]];
    let second = [to[0] - at[0], to[1] - at[1]];
    (
        first[0] * second[0] + first[1] * second[1],
        (first[0] * second[1] - first[1] * second[0]).abs(),
    )
}

/// Whether the angles at the first corners of `first` and `second`, each
/// in `[0, π]`, sum past `π + FLIP_SLACK`. With `c` and `s` the scaled
/// cosines and sines of the two angles, the scaled sine of the sum is
/// `n = c₁s₂ + s₁c₂` and its scaled cosine is `c₁c₂ - s₁s₂`, both against
/// the squared scale `(c₁² + s₁²)(c₂² + s₂²)`. A sum in `(π + slack, 3π/2]`
/// has `n < 0` and `n²` past the squared sine of the slack times that
/// scale; a sum in `(3π/2, 2π)` has `n < 0` and a positive cosine; a sum of
/// `2π` is two straight angles.
fn opposite_angles_pass_half_turn(first: [Uv; 3], second: [Uv; 3]) -> bool {
    let (c1, s1) = corner(first);
    let (c2, s2) = corner(second);
    let sine = c1 * s2 + s1 * c2;
    if sine == 0.0 {
        return s1 == 0.0 && s2 == 0.0 && c1 < 0.0 && c2 < 0.0;
    }
    if sine > 0.0 {
        return false;
    }
    c1 * c2 - s1 * s2 > 0.0
        || sine * sine
            > FLIP_SLACK_SINE * FLIP_SLACK_SINE * (c1 * c1 + s1 * s1) * (c2 * c2 + s2 * s2)
}

/// Which of two interior edges is longer. Lengths that agree within
/// [`crate::count::SPLIT_RATIO`] pick the lower vertex-id pair.
fn longer_edge(
    points: &[Point3],
    first: (usize, usize),
    second: (usize, usize),
) -> std::cmp::Ordering {
    let length = |edge: (usize, usize)| distance(points[edge.0], points[edge.1]);
    match cmp_ranked(length(first), length(second)) {
        std::cmp::Ordering::Equal => key(first.0, first.1).cmp(&key(second.0, second.1)),
        order => order,
    }
}

/// The lengths of the partial derivatives at `uv`, each kept above a share
/// of the other so that a pole does not collapse the metric.
pub(crate) fn scales(partials: cadmpeg_ir::eval::SurfacePartials) -> [f64; 2] {
    let (u, v) = (
        crate::plane::length(partials.du),
        crate::plane::length(partials.dv),
    );
    let floor = u.max(v) * METRIC_FLOOR;
    if floor.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return [1.0, 1.0];
    }
    [u.max(floor), v.max(floor)]
}

/// The limits of one refinement.
pub(crate) struct Limits {
    pub(crate) chord: f64,
    pub(crate) angle: f64,
    pub(crate) max_vertices: usize,
}

impl Mesh {
    fn insert(&mut self, uv: Uv, sample: &crate::surface::VertexSample) -> Result<u32, Refusal> {
        let v = index(self.uv.len())?;
        self.uv.push(uv);
        self.points.push(sample.point);
        self.normals.push(sample.normal);
        self.scales.push(sample.scales);
        Ok(v)
    }

    fn length(&self, (a, b): (usize, usize)) -> f64 {
        let delta = [0, 1].map(|i| {
            (self.uv[b][i] - self.uv[a][i])
                * (0.5 * (self.scales[a][i] + self.scales[b][i]) * self.anisotropy[i])
        });
        (delta[0] * delta[0] + delta[1] * delta[1]).sqrt()
    }

    /// The squared length of the parameter run from `a` to `b` at the
    /// surface's speed, in the surface metric.
    fn run_sq(&self, (a, b): (usize, usize)) -> f64 {
        let delta = [0, 1].map(|i| {
            (self.uv[b][i] - self.uv[a][i]) * (0.5 * (self.scales[a][i] + self.scales[b][i]))
        });
        delta[0] * delta[0] + delta[1] * delta[1]
    }

    pub(crate) fn refine(
        &mut self,
        carrier: &Carrier<'_, '_>,
        limits: &Limits,
        grid: Option<&Grid>,
    ) -> Result<bool, Refusal> {
        let mut stack = Vec::new();
        if let Some(grid) = grid {
            self.seed(carrier, limits, grid, &mut stack)?;
        }
        let total: f64 = self
            .triangles
            .iter()
            .map(|tri| {
                let [a, b, c] = tri.corners();
                cross2(self.uv[a], self.uv[b], self.uv[c]).abs()
            })
            .sum();
        let smallest = total * SMALLEST_AREA_RATIO;
        let chord_sq = limits.chord.powi(2);
        let limit_sq = (limits.chord * (1.0 + SPLIT_RATIO)).powi(2);
        let angle = limits.angle * (1.0 + SPLIT_RATIO);
        let cosine = angle.min(std::f64::consts::PI).portable_cos();
        let mut exhausted = self.uv.len() >= limits.max_vertices;
        let mut queue: Vec<_> = (0..self.triangles.len()).collect();
        for tri in &mut self.triangles {
            tri.pending = true;
        }
        while let Some(at) = queue.pop() {
            self.triangles[at].pending = false;
            let tri = self.triangles[at];
            let [a, b, c] = tri.corners();
            let sides = [(a, b), (b, c), (c, a)];
            let turned = |from: usize, to: usize| {
                matches!((self.normals[from], self.normals[to]),
                    (Some(first), Some(second)) if angle < std::f64::consts::PI && dot(first, second) < cosine)
            };
            let centre = [0, 1].map(|i| (self.uv[a][i] + self.uv[b][i] + self.uv[c][i]) / 3.0);
            let centred = |mesh: &Self| -> Result<bool, Refusal> {
                Ok(carrier.point_uncached(centre)?.is_none_or(|on| {
                    dist_sq(
                        on,
                        centroid3(mesh.points[a], mesh.points[b], mesh.points[c]),
                    ) <= limit_sq
                }))
            };
            // A triangle with every side within the chord limit sags less
            // than it on a smooth surface, and an error past the limit comes
            // from corners off the surface, which no split removes. A normal
            // that still turns past the angle limit across so short a side
            // comes from a crease or singular point. Corners that meet in
            // space across a seam can still span the surface between them:
            // a side that runs farther at the surface's speed needs the
            // triangle's centre on the surface.
            let near = sides
                .iter()
                .all(|&(from, to)| dist_sq(self.points[from], self.points[to]) <= chord_sq);
            let short =
                near && (sides.iter().all(|&side| self.run_sq(side) <= limit_sq) || centred(self)?);
            if short && !self.faces_away([a, b, c]) {
                continue;
            }
            let mut missing = 0_u8;
            if !short {
                for (k, (from, to)) in sides.into_iter().enumerate() {
                    if tri.fixed(k) || tri.passed & (1 << k) != 0 {
                        continue;
                    }
                    if turned(from, to)
                        || carrier
                            .point(midpoint(self.uv[from], self.uv[to]))?
                            .is_some_and(|point| {
                                dist_sq(point, mid3(self.points[from], self.points[to])) > limit_sq
                            })
                    {
                        missing |= 1 << k;
                    } else {
                        self.triangles[at].passed |= 1 << k;
                        if let Some(twin) = tri.twin(k) {
                            self.triangles[twin.at()].passed |= 1 << twin.slot();
                        }
                    }
                }
            }
            // A short triangle that faces away is only repaired: a flip or
            // a split of a pole diameter. Splitting it further cannot unfold
            // a fold of the surface's own parameterization.
            let within = short || (missing == 0 && !near && centred(self)?);
            if within {
                if !self.faces_away([a, b, c]) {
                    continue;
                }
                let first = Side::first(at)?;
                if let Some(pair) = [first, first.next(), first.prev()]
                    .into_iter()
                    .find_map(|side| self.try_flip(side, true))
                {
                    for side in pair {
                        if !self.triangles[side.at()].pending {
                            self.triangles[side.at()].pending = true;
                            queue.push(side.at());
                        }
                    }
                    continue;
                }
                let Some(k) = self.pole_diameter(tri) else {
                    continue;
                };
                missing = 1 << k;
            } else if !self.stretched() {
                // In the surface metric the longest edge avoids slivers.
                missing = 0;
            }
            if self.uv.len() >= limits.max_vertices {
                return Ok(true);
            }
            if cross2(self.uv[a], self.uv[b], self.uv[c]).abs() <= smallest {
                exhausted = true;
                continue;
            }
            let longest = (0..3)
                .filter(|&k| !tri.fixed(k) && (missing == 0 || missing & (1 << k) != 0))
                .max_by(|&i, &j| {
                    let (first_side, second_side) = (sides[i], sides[j]);
                    if self.stretched() {
                        cmp_ranked(self.length(first_side), self.length(second_side)).then_with(
                            || {
                                key(first_side.0, first_side.1)
                                    .cmp(&key(second_side.0, second_side.1))
                            },
                        )
                    } else {
                        longer_edge(&self.points, first_side, second_side)
                    }
                });
            let first = Side::first(at)?;
            if let Some(k) = longest {
                let edge = [first, first.next(), first.prev()][k];
                self.split_edge(carrier, edge, &mut stack)?;
            } else {
                self.split_centre(carrier, first, centre, &mut stack)?;
            }
            if stack.is_empty() {
                exhausted = true;
                continue;
            }
            self.legalize(&mut stack, &mut queue);
        }
        Ok(exhausted)
    }

    /// A triangle with a pole as one corner and a diameter across
    /// the other two runs edge-on through the axis. Bisect the diameter
    /// when the two neighbouring facets cannot be retriangulated.
    fn pole_diameter(&self, tri: Tri) -> Option<usize> {
        let v = tri.corners();
        (0..3).find(|&k| {
            let [a, b, c] = [v[k], v[(k + 1) % 3], v[(k + 2) % 3]];
            !tri.fixed(k)
                && self.scales[c][0] <= METRIC_FLOOR * self.scales[c][1]
                && cadmpeg_ir::compare::floats_agree(
                    (self.uv[a][0] - self.uv[b][0]).abs(),
                    std::f64::consts::PI,
                )
        })
    }

    pub(crate) fn flip(&mut self) -> Result<(), Refusal> {
        let mut queue = VecDeque::new();
        let enqueue = |tris: &mut [Tri], queue: &mut VecDeque<Side>, side: Side| {
            let tri = &mut tris[side.at()];
            if !tri.fixed(side.slot())
                && tri.twin(side.slot()).is_some()
                && tri.queued & (1 << side.slot()) == 0
            {
                tri.queued |= 1 << side.slot();
                queue.push_back(side);
            }
        };
        for at in 0..self.triangles.len() {
            let first = Side::first(at)?;
            for side in [first, first.next(), first.prev()] {
                if self.triangles[at].adj[side.slot()] > side.0 {
                    enqueue(&mut self.triangles, &mut queue, side);
                }
            }
        }
        for _ in 0..FLIP_PASSES * queue.len() {
            let Some(side) = queue.pop_front() else {
                break;
            };
            self.triangles[side.at()].queued &= !(1 << side.slot());
            if let Some([a, b]) = self.try_flip(side, false) {
                for outer in [a, a.next(), b.next(), b.prev()] {
                    enqueue(&mut self.triangles, &mut queue, outer);
                }
            }
        }
        for tri in &mut self.triangles {
            tri.queued = 0;
        }
        Ok(())
    }

    fn try_flip(&mut self, side: Side, repair: bool) -> Option<[Side; 2]> {
        let left = self.triangles[side.at()];
        if left.fixed(side.slot()) {
            return None;
        }
        let twin = left.twin(side.slot())?;
        let right = self.triangles[twin.at()];
        let [va, vb, vc] = left.rotated(side);
        let vd = right.v[twin.prev().slot()];
        let [a, b, c, d] = [va, vb, vc, vd].map(|v| usize::try_from(v).unwrap_or_default());
        // Angles in the parameter plane stretched by the surface metric of
        // the four corners.
        let mut metric = [0.0; 2];
        for vertex in [a, b, c, d] {
            for (axis, value) in metric.iter_mut().enumerate() {
                *value += self.scales[vertex][axis] * self.anisotropy[axis] / 4.0;
            }
        }
        let lift = |vertex: usize| {
            [
                self.uv[vertex][0] * metric[0],
                self.uv[vertex][1] * metric[1],
            ]
        };
        if !repair
            && !opposite_angles_pass_half_turn(
                [lift(c), lift(a), lift(b)],
                [lift(d), lift(b), lift(a)],
            )
        {
            return None;
        }
        let new = [[c, a, d], [c, d, b]];
        if new.iter().any(|[first_side, second_side, third_side]| {
            cross2(
                self.uv[*first_side],
                self.uv[*second_side],
                self.uv[*third_side],
            ) <= 0.0
        }) {
            return None;
        }
        if repair && new.into_iter().any(|corners| self.faces_away(corners)) {
            return None;
        }
        let first_side = Side(side.0 & !3);
        let second_side = Side(twin.0 & !3);
        self.replace(first_side, [vc, va, vd]);
        self.replace(second_side, [vc, vd, vb]);
        self.transfer(first_side, left, side.prev());
        self.transfer(first_side.next(), right, twin.next());
        self.transfer(second_side.next(), right, twin.prev());
        self.transfer(second_side.prev(), left, side.next());
        self.pair(first_side.prev(), second_side);
        Some([first_side, second_side])
    }

    fn replace(&mut self, at: Side, v: [u32; 3]) {
        let tri = &mut self.triangles[at.at()];
        *tri = Tri {
            pending: tri.pending,
            queued: tri.queued,
            ..Tri::new(v)
        };
    }

    fn pair(&mut self, first_side: Side, second_side: Side) {
        self.triangles[first_side.at()].adj[first_side.slot()] = second_side.0;
        self.triangles[second_side.at()].adj[second_side.slot()] = first_side.0;
    }

    fn transfer(&mut self, to: Side, old: Tri, from: Side) {
        let tri = &mut self.triangles[to.at()];
        tri.adj[to.slot()] = old.adj[from.slot()];
        tri.fixed |= ((old.fixed >> from.slot()) & 1) << to.slot();
        tri.passed |= ((old.passed >> from.slot()) & 1) << to.slot();
        if let Some(twin) = old.twin(from.slot()) {
            self.triangles[twin.at()].adj[twin.slot()] = to.0;
        }
    }

    fn legalize(&mut self, stack: &mut Vec<Side>, queue: &mut Vec<usize>) {
        let mut steps = 0;
        while let Some(side) = stack.pop() {
            let tri = &mut self.triangles[side.at()];
            if !tri.pending {
                queue.push(side.at());
                tri.pending = true;
            }
            if steps < LEGALIZE_STEPS {
                if let Some([first_side, second_side]) = self.try_flip(side, false) {
                    stack.extend([first_side.next(), second_side.next()]);
                }
            }
            steps += 1;
        }
    }

    fn split_edge(
        &mut self,
        carrier: &Carrier<'_, '_>,
        side: Side,
        stack: &mut Vec<Side>,
    ) -> Result<(), Refusal> {
        let left = self.triangles[side.at()];
        let [a, b, _] = left.rotated(side);
        let uv = midpoint(
            self.uv[usize::try_from(a).unwrap_or_default()],
            self.uv[usize::try_from(b).unwrap_or_default()],
        );
        let Some(sample) = carrier.vertex_sample(uv, None)? else {
            return Ok(());
        };
        let twin = left.twin(side.slot());
        for old in std::iter::once(side).chain(twin) {
            let tri = self.triangles[old.at()];
            let corners = tri.corners();
            // A triangle whose corners meet in space, as across a seam, has
            // no side of the surface to keep.
            if tri.fixed == 0 || self.faces_away(corners) || self.collapsed(corners) {
                continue;
            }
            for k in 0..3 {
                if !tri.fixed(k) {
                    continue;
                }
                let (first, second) = (corners[k], corners[(k + 1) % 3]);
                let facing = crate::plane::cross(
                    sub(self.points[second], self.points[first]),
                    sub(sample.point, self.points[first]),
                );
                // Near a curved trim, a point on the surface can put the
                // triangle almost edge-on to the tangent plane.
                let min_projection = 0.5 * crate::plane::length(facing);
                if [self.normals[first], self.normals[second], sample.normal]
                    .into_iter()
                    .flatten()
                    .any(|n| dot(facing, n) < min_projection)
                {
                    return Ok(());
                }
            }
        }
        let v = self.insert(uv, &sample)?;
        let mut previous = None;
        for old in std::iter::once(side).chain(twin) {
            let tri = self.triangles[old.at()];
            let [a, b, c] = tri.rotated(old);
            let first_side = Side(old.0 & !3);
            let second_side = Side::first(self.triangles.len())?;
            self.replace(first_side, [a, v, c]);
            self.triangles.push(Tri::new([v, b, c]));
            self.pair(first_side.next(), second_side.prev());
            self.transfer(first_side.prev(), tri, old.prev());
            self.transfer(second_side.next(), tri, old.next());
            if let Some((i, j)) = previous {
                self.pair(i, second_side);
                self.pair(j, first_side);
            }
            previous = Some((first_side, second_side));
            stack.extend([first_side.prev(), second_side.next()]);
        }
        Ok(())
    }

    fn split_centre(
        &mut self,
        carrier: &Carrier<'_, '_>,
        at: Side,
        uv: Uv,
        stack: &mut Vec<Side>,
    ) -> Result<(), Refusal> {
        let Some(sample) = carrier.vertex_sample(uv, None)? else {
            return Ok(());
        };
        let centre = self.insert(uv, &sample)?;
        let tri = self.triangles[at.at()];
        let [a, b, c] = tri.v;
        let second_side = Side::first(self.triangles.len())?;
        let third_side = Side::first(self.triangles.len() + 1)?;
        self.replace(at, [a, b, centre]);
        self.triangles.push(Tri::new([b, c, centre]));
        self.triangles.push(Tri::new([c, a, centre]));
        for (first_side, next, old) in [
            (at, second_side, at),
            (second_side, third_side, at.next()),
            (third_side, at, at.prev()),
        ] {
            self.transfer(first_side, tri, old);
            self.pair(first_side.next(), next.prev());
            stack.push(first_side);
        }
        Ok(())
    }

    pub(crate) fn grid(
        &mut self,
        carrier: &Carrier<'_, '_>,
        limits: &Limits,
    ) -> Result<Option<Grid>, Refusal> {
        if carrier.planar() || self.uv.is_empty() {
            return Ok(None);
        }
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for uv in &self.uv {
            for axis in 0..2 {
                low[axis] = low[axis].min(uv[axis]);
                high[axis] = high[axis].max(uv[axis]);
            }
        }
        let span_within = |curvature: f64, extent: f64| {
            if curvature > 0.0 {
                (8.0 * limits.chord / curvature)
                    .sqrt()
                    .min(limits.angle / curvature)
                    .min(extent)
            } else {
                extent
            }
        };
        let mut bending = [0.0_f64; 2];
        let mut needed = [0.0_f64; 2];
        let mut extent = [0.0_f64; 2];
        let mut speed = [[f64::INFINITY, 0.0_f64]; 2];
        let samples_u = if carrier.axially_symmetric() {
            0
        } else {
            ANISOTROPY_SAMPLES
        };
        for i in 0..=samples_u {
            for j in 0..=ANISOTROPY_SAMPLES {
                let fraction = |k: u8| f64::from(k) / f64::from(ANISOTROPY_SAMPLES);
                let uv = [
                    low[0] + (high[0] - low[0]) * fraction(i),
                    low[1] + (high[1] - low[1]) * fraction(j),
                ];
                let scale = carrier.partials(uv)?.map_or([1.0, 1.0], scales);
                for axis in 0..2 {
                    let span = high[axis] - low[axis];
                    let curvature = carrier.curvature(uv, axis, span, scale[axis])?.abs();
                    let length = span * scale[axis];
                    bending[axis] = bending[axis].max(curvature);
                    extent[axis] = extent[axis].max(length);
                    needed[axis] = needed[axis].max(length / span_within(curvature, length));
                    speed[axis] = [
                        speed[axis][0].min(scale[axis]),
                        speed[axis][1].max(scale[axis]),
                    ];
                }
            }
        }
        // A pole or apex collapses a partial derivative, and a face that
        // reaches toward one keeps the surface metric.
        let regular = speed
            .iter()
            .all(|[slowest, fastest]| *slowest > ANISOTROPY_REGULAR_RATIO * fastest);
        let allowed = [0, 1].map(|axis| span_within(bending[axis], extent[axis]));
        let shorter = allowed[0].min(allowed[1]);
        if regular
            && shorter > 0.0
            && shorter.is_finite()
            && allowed[0].max(allowed[1]) > 1.25 * shorter
        {
            self.anisotropy = allowed.map(|span| (shorter / span).max(1e-4));
        }
        // Each sample needs the lines that its own speed and curvature ask
        // for, and the grid takes the most that any sample needs. The fastest
        // speed and the highest curvature of different samples together
        // would seed an unevenly parameterized face far past its limits.
        // A diagonal consumes both directions' error budgets.
        let diagonal = if self.stretched() && needed.iter().all(|&count| count > 1.0) {
            std::f64::consts::SQRT_2
        } else {
            1.0
        };
        let spans = [0, 1].map(|i| ceil_count(diagonal * needed[i]).unwrap_or(1).max(1));
        let lines = spans.map(|count| count - 1);
        if lines.contains(&0)
            || lines[0]
                .checked_mul(lines[1])
                .is_none_or(|n| n > limits.max_vertices / 2)
        {
            return Ok(None);
        }
        let step = [0, 1].map(|i| {
            (high[i] - low[i]) / cadmpeg_core::convert::f64_from_index(spans[i]).unwrap_or(1.0)
        });
        Ok(Some(Grid { low, step, lines }))
    }

    fn seed(
        &mut self,
        carrier: &Carrier<'_, '_>,
        limits: &Limits,
        grid: &Grid,
        stack: &mut Vec<Side>,
    ) -> Result<(), Refusal> {
        let Grid {
            low,
            step,
            lines: [columns, rows],
        } = *grid;
        let mut hint = 0;
        let mut queue = Vec::new();
        for column in 1..=columns {
            for row in 1..=rows {
                if self.uv.len() >= limits.max_vertices {
                    return Ok(());
                }
                let uv = [
                    low[0]
                        + step[0]
                            * cadmpeg_core::convert::f64_from_index(column).unwrap_or_default(),
                    low[1]
                        + step[1] * cadmpeg_core::convert::f64_from_index(row).unwrap_or_default(),
                ];
                let Some(at) = self.locate(hint, uv) else {
                    continue;
                };
                hint = at;
                let [a, b, c] = self.triangles[at].corners();
                // Keep half a step from the triangle's corners.
                let near = [a, b, c].into_iter().any(|corner| {
                    let du = (self.uv[corner][0] - uv[0]) / step[0];
                    let dv = (self.uv[corner][1] - uv[1]) / step[1];
                    du * du + dv * dv < 0.25
                });
                if !near {
                    self.split_centre(carrier, Side::first(at)?, uv, stack)?;
                    self.legalize(stack, &mut queue);
                }
            }
        }
        Ok(())
    }

    fn locate(&self, mut at: usize, uv: Uv) -> Option<usize> {
        let exit = |tri: Tri| {
            let corners = tri.corners();
            let mut exit = None;
            let mut worst = 0.0;
            for k in 0..3 {
                let side = cross2(self.uv[corners[k]], self.uv[corners[(k + 1) % 3]], uv);
                if side <= worst {
                    exit = Some((k, side));
                    worst = side;
                }
            }
            exit
        };
        for _ in 0..WALK_STEPS.min(self.triangles.len()) {
            let tri = self.triangles[at];
            let Some((k, gap)) = exit(tri) else {
                return Some(at);
            };
            if gap == 0.0 {
                return None;
            }
            let Some(next) = tri.twin(k) else {
                break;
            };
            at = next.at();
        }
        self.triangles.iter().position(|tri| exit(*tri).is_none())
    }

    /// Whether the corners of a triangle span no area in space.
    fn collapsed(&self, [a, b, c]: [usize; 3]) -> bool {
        let (pa, pb, pc) = (self.points[a], self.points[b], self.points[c]);
        let longest = dist_sq(pa, pb).max(dist_sq(pb, pc)).max(dist_sq(pc, pa));
        crate::plane::length(crate::plane::cross(sub(pb, pa), sub(pc, pa)))
            <= COLLAPSED_RATIO * longest
    }

    /// Whether flips judge angles in a metric stretched along one
    /// parameter.
    pub(crate) fn stretched(&self) -> bool {
        self.anisotropy != [1.0, 1.0]
    }

    /// Whether a triangle faces against the surface normal at one of its
    /// corners: the mesh folds over itself there.
    pub(crate) fn folded(&self) -> bool {
        self.triangles
            .iter()
            .any(|tri| self.faces_away(tri.corners()))
    }

    /// The share of the mesh's model area in triangles that face away from
    /// the surface normal at one of their corners.
    pub(crate) fn folded_share(&self) -> f64 {
        let mut total = 0.0;
        let mut away = 0.0;
        for tri in &self.triangles {
            let [a, b, c] = tri.corners();
            let facing = crate::plane::cross(
                crate::plane::sub(self.points[b], self.points[a]),
                crate::plane::sub(self.points[c], self.points[a]),
            );
            let area = crate::plane::length(facing) / 2.0;
            total += area;
            if self.faces_away([a, b, c]) {
                away += area;
            }
        }
        if total > 0.0 {
            away / total
        } else {
            0.0
        }
    }

    /// Whether the triangle `corners` faces away from the surface normal at
    /// one of its corners.
    fn faces_away(&self, [a, b, c]: [usize; 3]) -> bool {
        let facing = crate::plane::cross(
            crate::plane::sub(self.points[b], self.points[a]),
            crate::plane::sub(self.points[c], self.points[a]),
        );
        // At a pole, an edge spanning opposite meridians can face
        // exactly sideways. Its winding is lost at display precision.
        let edge_on = f64::from(f32::EPSILON) * crate::plane::length(facing);
        [a, b, c]
            .into_iter()
            .filter_map(|corner| self.normals[corner])
            .any(|normal| crate::plane::dot(facing, normal) < edge_on)
    }
}

#[cfg(test)]
mod tests;
