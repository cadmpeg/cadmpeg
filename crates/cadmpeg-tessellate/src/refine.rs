// SPDX-License-Identifier: Apache-2.0
//! Refinement of a parameter-plane triangulation until it lies within the
//! chordal and normal-angle limits of the surface.
//!
//! A triangle that misses a limit splits its worst interior edge, together
//! with the triangle across it, or gains a vertex at its centroid when that
//! is worse or every edge is a face boundary. Boundary edges never split, so
//! the faces on both sides of an edge keep the same boundary points.

use cadmpeg_ir::math::portable::Portable;
use std::collections::BTreeSet;

use cadmpeg_ir::math::{Point3, Vector3};

use crate::count::{cmp_ranked, exceeds_limit, floor_count};
use crate::face::Refusal;
use crate::plane::{angle, centroid3, cross2, distance, mid3, midpoint, Uv};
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
const ANISOTROPY_SAMPLES: u8 = 4;
/// Ratio of a partial derivative's smallest length on a face to its
/// largest above which the face's parameterization is regular.
const ANISOTROPY_REGULAR_RATIO: f64 = 1e-2;
/// Smallest ratio of one metric scale to the other.
const METRIC_FLOOR: f64 = 1e-6;

/// A triangulated domain.
#[derive(Clone)]
pub(crate) struct Mesh {
    pub(crate) uv: Vec<Uv>,
    pub(crate) points: Vec<Point3>,
    /// Surface normals, unnormalized, where the surface has one.
    pub(crate) normals: Vec<Option<Vector3>>,
    /// The lengths of the two partial derivatives at each vertex: the
    /// metric in which flips judge angles.
    pub(crate) scales: Vec<[f64; 2]>,
    pub(crate) triangles: Vec<Option<[usize; 3]>>,
    /// Face boundary segments, by ordered vertex pair.
    pub(crate) fixed: BTreeSet<(usize, usize)>,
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

/// The triangles on each edge of a mesh. Each vertex lists its higher
/// neighbours in ascending order, each with the triangles on that edge, so
/// lookups and iteration use the same edge order.
#[derive(Default)]
struct Edges {
    by_low: Vec<Vec<Edge>>,
}

#[derive(Clone, Copy)]
enum FlipPass {
    Legalize,
    Sweep,
}

struct Edge {
    high: usize,
    triangles: Incident,
    changed: bool,
}

/// Triangle indices in insertion order. Only non-manifold edges need a list.
#[derive(Clone, Default)]
enum Incident {
    #[default]
    Empty,
    One(usize),
    Two([usize; 2]),
    Many(Vec<usize>),
}

impl Incident {
    fn as_slice(&self) -> &[usize] {
        match self {
            Self::Empty => &[],
            Self::One(at) => std::slice::from_ref(at),
            Self::Two(pair) => pair,
            Self::Many(indices) => indices,
        }
    }

    fn push(&mut self, at: usize) {
        match self {
            Self::Empty => *self = Self::One(at),
            Self::One(first) => *self = Self::Two([*first, at]),
            Self::Two([first, second]) => *self = Self::Many(vec![*first, *second, at]),
            Self::Many(indices) => indices.push(at),
        }
    }

    fn remove(&mut self, at: usize) {
        match self {
            Self::One(only) if *only == at => *self = Self::Empty,
            Self::Two([first, second]) if *first == at && *second == at => *self = Self::Empty,
            Self::Two([first, second]) if *first == at => *self = Self::One(*second),
            Self::Two([first, second]) if *second == at => *self = Self::One(*first),
            Self::Many(indices) => indices.retain(|other| *other != at),
            _ => {}
        }
    }
}

impl Edges {
    fn find_mut(&mut self, (low, high): (usize, usize)) -> Option<&mut Edge> {
        let neighbours = self.by_low.get_mut(low)?;
        let at = neighbours
            .binary_search_by_key(&high, |edge| edge.high)
            .ok()?;
        Some(&mut neighbours[at])
    }

    fn get(&self, (low, high): (usize, usize)) -> Option<&Incident> {
        let neighbours = self.by_low.get(low)?;
        let at = neighbours
            .binary_search_by_key(&high, |edge| edge.high)
            .ok()?;
        Some(&neighbours[at].triangles)
    }

    /// Mark an edge for the next sweep and return its incident triangles.
    fn entry(&mut self, (low, high): (usize, usize)) -> &mut Incident {
        if self.by_low.len() <= low {
            self.by_low.resize_with(low + 1, Vec::new);
        }
        let neighbours = &mut self.by_low[low];
        let at = neighbours.partition_point(|edge| edge.high < high);
        if neighbours.get(at).is_none_or(|edge| edge.high != high) {
            neighbours.insert(
                at,
                Edge {
                    high,
                    triangles: Incident::Empty,
                    changed: false,
                },
            );
        }
        neighbours[at].changed = true;
        &mut neighbours[at].triangles
    }

    /// Every edge with its triangles, in ascending edge order.
    fn iter(&self) -> impl Iterator<Item = ((usize, usize), &[usize])> {
        self.by_low
            .iter()
            .enumerate()
            .flat_map(|(low, neighbours)| {
                neighbours
                    .iter()
                    .map(move |edge| ((low, edge.high), edge.triangles.as_slice()))
            })
    }

    fn keys(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.iter().map(|(edge, _)| edge)
    }

    /// Start the next phase with only the edges of the current triangles.
    fn discard_unused(&mut self) {
        for neighbours in &mut self.by_low {
            neighbours.retain(|edge| !edge.triangles.as_slice().is_empty());
        }
    }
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
pub(crate) fn scales(carrier: &Carrier<'_, '_>, uv: Uv) -> Result<[f64; 2], Refusal> {
    let Some(partials) = carrier.partials(uv)? else {
        return Ok([1.0, 1.0]);
    };
    let (u, v) = (
        crate::plane::length(partials.du),
        crate::plane::length(partials.dv),
    );
    let floor = u.max(v) * METRIC_FLOOR;
    if floor.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return Ok([1.0, 1.0]);
    }
    Ok([u.max(floor), v.max(floor)])
}

/// The limits of one refinement.
pub(crate) struct Limits {
    pub(crate) chord: f64,
    pub(crate) angle: f64,
    pub(crate) max_vertices: usize,
}

impl Mesh {
    fn add_vertex(&mut self, carrier: &Carrier<'_, '_>, uv: Uv) -> Result<Option<usize>, Refusal> {
        let Some(point) = carrier.point(uv)? else {
            return Ok(None);
        };
        self.uv.push(uv);
        self.points.push(point);
        self.normals.push(carrier.normal(uv)?);
        self.scales.push(scales(carrier, uv)?);
        Ok(Some(self.uv.len() - 1))
    }

    fn edges(&self) -> Edges {
        let mut map = Edges::default();
        for (at, triangle) in self.triangles.iter().enumerate() {
            if let Some([a, b, c]) = triangle {
                for (from, to) in [(*a, *b), (*b, *c), (*c, *a)] {
                    map.entry(key(from, to)).push(at);
                }
            }
        }
        map
    }

    /// Seeds the interior, refines every triangle to `limits` and flips the
    /// resulting mesh. Each replacement appends its triangles to each edge
    /// in the same order as a fresh traversal of the mesh.
    pub(crate) fn refine(
        &mut self,
        carrier: &Carrier<'_, '_>,
        limits: &Limits,
        stretch: bool,
    ) -> Result<bool, Refusal> {
        let mut edges = self.edges();
        if !carrier.planar() {
            self.seed(carrier, limits, stretch, &mut edges)?;
            edges.discard_unused();
        }
        let mut exhausted = false;
        let total: f64 = self
            .triangles
            .iter()
            .flatten()
            .map(|[a, b, c]| cross2(self.uv[*a], self.uv[*b], self.uv[*c]).abs())
            .sum();
        let smallest = total * SMALLEST_AREA_RATIO;
        let mut queue: Vec<usize> = (0..self.triangles.len()).collect();
        while let Some(at) = queue.pop() {
            if self.uv.len() >= limits.max_vertices {
                exhausted = true;
                break;
            }
            let Some([a, b, c]) = self.triangles[at] else {
                continue;
            };
            // A triangle with every side within the chord limit sags less
            // than it on a smooth surface; an error past the limit comes
            // from boundary samples off the surface, which no split removes.
            if [(a, b), (b, c), (c, a)]
                .into_iter()
                .all(|(from, to)| distance(self.points[from], self.points[to]) <= limits.chord)
            {
                continue;
            }
            let mut worst_edge: Option<f64> = None;
            let sides = [(a, b), (b, c), (c, a)];
            let mut interior = [false; 3];
            let mut missing = [false; 3];
            let mut turned = false;
            for (i, (from, to)) in sides.into_iter().enumerate() {
                if self.fixed.contains(&key(from, to)) {
                    continue;
                }
                let on = carrier.point(midpoint(self.uv[from], self.uv[to]))?;
                interior[i] = true;
                let edge_turned = match (self.normals[from], self.normals[to]) {
                    (Some(first), Some(second)) => {
                        exceeds_limit(angle(first, second), limits.angle)
                    }
                    _ => false,
                };
                turned |= edge_turned;
                if let Some(on) = on {
                    let error = distance(on, mid3(self.points[from], self.points[to]));
                    if worst_edge.is_none_or(|worst| error > worst) {
                        worst_edge = Some(error);
                    }
                    missing[i] = exceeds_limit(error, limits.chord) || edge_turned;
                }
            }
            let centre = [
                (self.uv[a][0] + self.uv[b][0] + self.uv[c][0]) / 3.0,
                (self.uv[a][1] + self.uv[b][1] + self.uv[c][1]) / 3.0,
            ];
            let centre_error = carrier.point(centre)?.map_or(0.0, |on| {
                distance(
                    on,
                    centroid3(self.points[a], self.points[b], self.points[c]),
                )
            });
            let edge_error = worst_edge.unwrap_or(0.0);
            if !exceeds_limit(edge_error, limits.chord)
                && !exceeds_limit(centre_error, limits.chord)
                && !turned
            {
                continue;
            }
            if cross2(self.uv[a], self.uv[b], self.uv[c]).abs() <= smallest {
                exhausted = true;
                continue;
            }
            // In a stretched mesh the longest interior edge that misses a
            // limit splits, which keeps an edge that already lies on the
            // surface, as one along a ruling does. Otherwise the longest
            // interior edge splits, which keeps triangles from thinning, and
            // a triangle bounded only by fixed edges gains a vertex at its
            // centroid.
            let candidates = if self.stretched() && missing.contains(&true) {
                missing
            } else {
                interior
            };
            let longest = sides
                .into_iter()
                .zip(candidates)
                .filter_map(|(side, eligible)| eligible.then_some(side))
                .max_by(|first, second| longer_edge(&self.points, *first, *second));
            let start = self.triangles.len();
            match longest {
                Some(edge) => {
                    let uv = midpoint(self.uv[edge.0], self.uv[edge.1]);
                    self.split_edge(carrier, &mut edges, edge, uv)?;
                }
                None => self.split_centre(carrier, &mut edges, at, centre)?,
            }
            queue.extend(start..self.triangles.len());
        }
        edges.discard_unused();
        self.flip_edges(edges);
        Ok(exhausted)
    }

    /// Flips interior edges toward a Delaunay triangulation of the model
    /// points.
    pub(crate) fn flip(&mut self) {
        self.flip_edges(self.edges());
    }

    fn flip_edges(&mut self, mut edges: Edges) {
        // An edge whose two triangles are unchanged since it last held keeps
        // holding, so only an edge of a flipped quadrilateral is judged again.
        for _ in 0..FLIP_PASSES {
            let mut flipped = false;
            let candidates: Vec<(usize, usize)> = edges.keys().collect();
            for edge in candidates {
                if self.try_flip(&mut edges, edge, FlipPass::Sweep).is_some() {
                    flipped = true;
                }
            }
            if !flipped {
                break;
            }
        }
        self.triangles.retain(Option::is_some);
    }

    /// Flips `edge` when the two angles opposite it sum past a half turn and
    /// both new triangles keep their parameter-plane orientation. Returns the
    /// two vertices opposite the old edge, which the new edge joins.
    fn try_flip(
        &mut self,
        edges: &mut Edges,
        edge: (usize, usize),
        pass: FlipPass,
    ) -> Option<(usize, usize)> {
        let diagonal = edges.find_mut(edge)?;
        if matches!(pass, FlipPass::Sweep) && !std::mem::take(&mut diagonal.changed) {
            return None;
        }
        if self.fixed.contains(&edge) {
            return None;
        }
        let &[first, second] = diagonal.triangles.as_slice() else {
            return None;
        };
        let (t1, t2) = (self.triangles[first]?, self.triangles[second]?);
        let opposite = |triangle: [usize; 3]| {
            (0..3)
                .find(|k| key(triangle[*k], triangle[(k + 1) % 3]) == edge)
                .map(|k| (triangle[k], triangle[(k + 1) % 3], triangle[(k + 2) % 3]))
        };
        let ((a, b, c), (_, _, d)) = (opposite(t1)?, opposite(t2)?);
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
        if !opposite_angles_pass_half_turn([lift(c), lift(a), lift(b)], [lift(d), lift(b), lift(a)])
        {
            return None;
        }
        let new = [[c, a, d], [c, d, b]];
        if new
            .iter()
            .any(|[p, q, r]| cross2(self.uv[*p], self.uv[*q], self.uv[*r]) <= 0.0)
        {
            return None;
        }
        if a == b || c == d || [a, b].contains(&c) || [a, b].contains(&d) {
            self.replace(edges, first, &new[..1]);
            self.replace(edges, second, &new[1..]);
        } else {
            let next = self.triangles.len();
            self.triangles[first] = None;
            self.triangles[second] = None;
            self.triangles.extend(new.map(Some));
            diagonal.triangles = Incident::Empty;
            for (side, old, fresh) in [
                (key(a, c), first, next),
                (key(b, c), first, next + 1),
                (key(a, d), second, next),
                (key(b, d), second, next + 1),
            ] {
                let sharing = edges.entry(side);
                sharing.remove(old);
                sharing.push(fresh);
            }
            let sharing = edges.entry(key(c, d));
            sharing.push(next);
            sharing.push(next + 1);
        }
        Some((c, d))
    }

    /// Restores the Delaunay property around a new vertex `vertex`, whose
    /// triangles have the edges `opposite` across from it.
    fn legalize(&mut self, edges: &mut Edges, vertex: usize, opposite: Vec<(usize, usize)>) {
        let mut stack = opposite;
        let mut steps = 0_usize;
        while let Some((p, q)) = stack.pop() {
            steps += 1;
            if steps > LEGALIZE_STEPS {
                break;
            }
            if let Some((c, d)) = self.try_flip(edges, key(p, q), FlipPass::Legalize) {
                let other = if c == vertex { d } else { c };
                stack.push((p, other));
                stack.push((other, q));
            }
        }
    }

    fn replace(&mut self, edges: &mut Edges, at: usize, triangles: &[[usize; 3]]) {
        if let Some([a, b, c]) = self.triangles[at].take() {
            for (from, to) in [(a, b), (b, c), (c, a)] {
                if let Some(edge) = edges.find_mut(key(from, to)) {
                    edge.triangles.remove(at);
                }
            }
        }
        for triangle in triangles {
            let index = self.triangles.len();
            self.triangles.push(Some(*triangle));
            let [a, b, c] = *triangle;
            for (from, to) in [(a, b), (b, c), (c, a)] {
                edges.entry(key(from, to)).push(index);
            }
        }
    }

    fn split_edge(
        &mut self,
        carrier: &Carrier<'_, '_>,
        edges: &mut Edges,
        (from, to): (usize, usize),
        uv: Uv,
    ) -> Result<(), Refusal> {
        let sharing = edges.get(key(from, to)).cloned().unwrap_or_default();
        let (Some(point), normal) = (carrier.point(uv)?, carrier.normal(uv)?) else {
            return Ok(());
        };
        // A vertex that folds a triangle over its fixed boundary segment,
        // where the surface bows past the segment's chord, stays out.
        for at in sharing.as_slice() {
            let Some(corners) = self.triangles[*at] else {
                continue;
            };
            if self.faces_away(corners) {
                continue;
            }
            for k in 0..3 {
                let (first, second) = (corners[k], corners[(k + 1) % 3]);
                if key(first, second) == key(from, to) || !self.fixed.contains(&key(first, second))
                {
                    continue;
                }
                let facing = crate::plane::cross(
                    crate::plane::sub(self.points[second], self.points[first]),
                    crate::plane::sub(point, self.points[first]),
                );
                let away = [self.normals[first], self.normals[second], normal]
                    .into_iter()
                    .flatten()
                    .any(|normal| crate::plane::dot(facing, normal) < 0.0);
                if away {
                    return Ok(());
                }
            }
        }
        let Some(middle) = self.add_vertex(carrier, uv)? else {
            return Ok(());
        };
        let mut opposite = Vec::new();
        for &at in sharing.as_slice() {
            let Some(corners) = self.triangles[at] else {
                continue;
            };
            // Rotate the corners so the split edge is the first one.
            let Some(start) =
                (0..3).find(|k| key(corners[*k], corners[(k + 1) % 3]) == key(from, to))
            else {
                continue;
            };
            let (first, second, apex) = (
                corners[start],
                corners[(start + 1) % 3],
                corners[(start + 2) % 3],
            );
            self.replace(edges, at, &[[first, middle, apex], [middle, second, apex]]);
            opposite.push((first, apex));
            opposite.push((second, apex));
        }
        self.legalize(edges, middle, opposite);
        Ok(())
    }

    /// Inserts interior vertices on a grid whose spacing along each
    /// parameter is what the chord and angle limits allow for the surface's
    /// curvature in that direction, and never less than the median boundary
    /// segment, so that refinement starts from well-shaped triangles.
    fn seed(
        &mut self,
        carrier: &Carrier<'_, '_>,
        limits: &Limits,
        stretch: bool,
        edges: &mut Edges,
    ) -> Result<(), Refusal> {
        let mut lengths: Vec<f64> = self
            .fixed
            .iter()
            .map(|(from, to)| distance(self.points[*from], self.points[*to]))
            .filter(|length| *length > 0.0)
            .collect();
        if lengths.is_empty() || self.uv.is_empty() {
            return Ok(());
        }
        lengths.sort_by(f64::total_cmp);
        let spacing = lengths[lengths.len() / 2];
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for uv in &self.uv {
            for axis in 0..2 {
                low[axis] = low[axis].min(uv[axis]);
                high[axis] = high[axis].max(uv[axis]);
            }
        }
        let centre = [
            f64::midpoint(low[0], high[0]),
            f64::midpoint(low[1], high[1]),
        ];
        let metric = scales(carrier, centre)?;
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
        let mut step = [0.0; 2];
        for axis in 0..2 {
            let extent = (high[axis] - low[axis]) * metric[axis];
            let curvature =
                carrier.curvature(centre, axis, high[axis] - low[axis], metric[axis])?;
            step[axis] = span_within(curvature, extent).max(spacing) / metric[axis];
        }
        // The anisotropy takes the largest curvature across the face, so it
        // stretches only a direction the whole face does not bend along.
        let mut bending = [0.0_f64; 2];
        let mut extent = [0.0_f64; 2];
        let mut speed = [[f64::INFINITY, 0.0_f64]; 2];
        // Bending only grows and extent only widens with more samples, so
        // once neither direction may span the face, none will.
        let bent = |bending: [f64; 2], extent: [f64; 2]| {
            (0..2).all(|axis| span_within(bending[axis], extent[axis]) < extent[axis])
        };
        'samples: for i in 0..=ANISOTROPY_SAMPLES {
            for j in 0..=ANISOTROPY_SAMPLES {
                if bent(bending, extent) {
                    break 'samples;
                }
                let fraction = |k: u8| f64::from(k) / f64::from(ANISOTROPY_SAMPLES);
                let uv = [
                    low[0] + (high[0] - low[0]) * fraction(i),
                    low[1] + (high[1] - low[1]) * fraction(j),
                ];
                let scale = scales(carrier, uv)?;
                for axis in 0..2 {
                    let span = high[axis] - low[axis];
                    bending[axis] =
                        bending[axis].max(carrier.curvature(uv, axis, span, scale[axis])?.abs());
                    extent[axis] = extent[axis].max(span * scale[axis]);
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
        // Only a direction in which one triangle may span the whole face
        // stretches: the face is straight along it, as a cylinder is along
        // its rulings.
        let straight = (0..2).any(|axis| allowed[axis] >= extent[axis]);
        let shorter = allowed[0].min(allowed[1]);
        if stretch && regular && straight && shorter > 0.0 && shorter.is_finite() {
            self.anisotropy = allowed.map(|span| shorter / span);
        }
        let counts = [0, 1].map(|axis| floor_count((high[axis] - low[axis]) / step[axis]));
        let [Some(columns), Some(rows)] = counts else {
            return Ok(());
        };
        if columns
            .checked_mul(rows)
            .is_none_or(|count| count > limits.max_vertices / 2)
        {
            return Ok(());
        }
        // Seeding splits interior triangles only, so the mesh boundary stays.
        let boundary: Vec<(usize, usize)> = edges
            .iter()
            .filter(|(_, sharing)| sharing.len() == 1)
            .map(|(edge, _)| edge)
            .collect();
        for column in 1..=columns {
            for row in 1..=rows {
                let (Some(column), Some(row)) = (
                    cadmpeg_core::convert::f64_from_index(column),
                    cadmpeg_core::convert::f64_from_index(row),
                ) else {
                    continue;
                };
                let uv = [
                    low[0] + step[0] * (column - 0.5),
                    low[1] + step[1] * (row - 0.5),
                ];
                let Some(at) = self.locate(edges, &boundary, uv) else {
                    continue;
                };
                let Some([a, b, c]) = self.triangles[at] else {
                    continue;
                };
                // Keep half a step from the triangle's corners.
                let near = [a, b, c].into_iter().any(|corner| {
                    let du = (self.uv[corner][0] - uv[0]) / step[0];
                    let dv = (self.uv[corner][1] - uv[1]) / step[1];
                    du.portable_hypot(dv) < 0.5
                });
                if !near {
                    self.split_centre(carrier, edges, at, uv)?;
                }
            }
        }
        Ok(())
    }

    /// The triangle whose interior holds `uv`. The search walks from the
    /// newest triangle toward `uv` across the side it lies beyond, and scans
    /// every triangle when the walk leaves the mesh or runs long.
    fn locate(&self, edges: &Edges, boundary: &[(usize, usize)], uv: Uv) -> Option<usize> {
        let inside = |[a, b, c]: [usize; 3]| {
            cross2(self.uv[a], self.uv[b], uv) > 0.0
                && cross2(self.uv[b], self.uv[c], uv) > 0.0
                && cross2(self.uv[c], self.uv[a], uv) > 0.0
        };
        let mut at = self.triangles.iter().rposition(Option::is_some)?;
        for _ in 0..WALK_STEPS {
            let Some([a, b, c]) = self.triangles[at] else {
                break;
            };
            let mut exit: Option<((usize, usize), f64)> = None;
            for (from, to) in [(a, b), (b, c), (c, a)] {
                let side = cross2(self.uv[from], self.uv[to], uv);
                if side <= 0.0 && exit.is_none_or(|(_, worst)| side < worst) {
                    exit = Some(((from, to), side));
                }
            }
            let Some((edge, _)) = exit else {
                return Some(at);
            };
            let next = edges.get(key(edge.0, edge.1)).and_then(|sharing| {
                sharing
                    .as_slice()
                    .iter()
                    .copied()
                    .find(|other| *other != at)
            });
            match next {
                Some(other) => at = other,
                None if !self.encloses(boundary, uv) => return None,
                None => break,
            }
        }
        self.triangles
            .iter()
            .position(|triangle| triangle.is_some_and(inside))
    }

    /// Whether the mesh boundary `boundary` winds around `uv`: a ray from
    /// `uv` along `+u` crosses it an odd number of times.
    fn encloses(&self, boundary: &[(usize, usize)], uv: Uv) -> bool {
        let mut inside = false;
        for &(from, to) in boundary {
            let (p, q) = (self.uv[from], self.uv[to]);
            if (p[1] > uv[1]) != (q[1] > uv[1]) {
                let crossing = p[0] + (uv[1] - p[1]) / (q[1] - p[1]) * (q[0] - p[0]);
                if uv[0] < crossing {
                    inside = !inside;
                }
            }
        }
        inside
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
            .flatten()
            .any(|corners| self.faces_away(*corners))
    }

    /// The share of the mesh's model area in triangles that face away from
    /// the surface normal at one of their corners.
    pub(crate) fn folded_share(&self) -> f64 {
        let mut total = 0.0;
        let mut away = 0.0;
        for corners in self.triangles.iter().flatten() {
            let [a, b, c] = *corners;
            let facing = crate::plane::cross(
                crate::plane::sub(self.points[b], self.points[a]),
                crate::plane::sub(self.points[c], self.points[a]),
            );
            let area = crate::plane::length(facing) / 2.0;
            total += area;
            if self.faces_away(*corners) {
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
        [a, b, c]
            .into_iter()
            .filter_map(|corner| self.normals[corner])
            .any(|normal| crate::plane::dot(facing, normal) < 0.0)
    }

    fn split_centre(
        &mut self,
        carrier: &Carrier<'_, '_>,
        edges: &mut Edges,
        at: usize,
        uv: Uv,
    ) -> Result<(), Refusal> {
        let Some([a, b, c]) = self.triangles[at] else {
            return Ok(());
        };
        let Some(centre) = self.add_vertex(carrier, uv)? else {
            return Ok(());
        };
        self.replace(edges, at, &[[a, b, centre], [b, c, centre], [c, a, centre]]);
        self.legalize(edges, centre, vec![(a, b), (b, c), (c, a)]);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
