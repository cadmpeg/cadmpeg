// SPDX-License-Identifier: Apache-2.0
//! Corrections of the patches when all of them are known.
//!
//! A patch grows without knowledge of the next one. A slice of a torus between
//! two of its sections is then a cylinder, a patch can hold slivers of its
//! tangent neighbour, and triangles between two patches can be in neither.

use std::collections::{BTreeSet, VecDeque};

use cadmpeg_ir::math::array::{add, cross, dot, norm, scale, sub};

use super::super::geom::V3;
use super::super::shape::{about, revolved, unit, Shape};
use super::{Curved, Patch, FIT_SAMPLES, FIT_TOLERANCE_MM};

/// Most rounds of joins and moves.
const ROUNDS: usize = 4;

/// Greatest difference of the radii of two slices of one torus.
const SLICE_RADIUS: f64 = 0.02;

/// Least sine of the angle between two slices of one torus.
const SLICE_ANGLE: f64 = 1.0e-3;

impl Curved<'_> {
    pub(super) fn settle(&mut self, mut patches: Vec<Patch>) -> Vec<Patch> {
        for _ in 0..ROUNDS {
            let mut owner = vec![None; self.facets.len()];
            for (index, patch) in patches.iter().enumerate() {
                for &facet in &patch.members {
                    owner[facet] = Some(index);
                }
            }
            let sliced = self.join_slices(&mut patches, &mut owner);
            let joined = self.join_patches(&mut patches, &mut owner);
            let moved = self.move_facets(&mut patches, &mut owner);
            patches.retain(|patch| !patch.members.is_empty());
            if !(sliced || joined || moved) {
                break;
            }
        }
        patches
    }

    /// Farthest distance of a vertex of `facet` from `shape`.
    fn off(&self, shape: &Shape, facet: usize) -> f64 {
        shape.worst(&self.points(std::iter::once(&facet)))
    }

    /// The pairs of patches with smooth neighbours in each other.
    fn neighbours(&self, patches: &[Patch], owner: &[Option<usize>]) -> BTreeSet<(usize, usize)> {
        let mut pairs = BTreeSet::new();
        for (index, patch) in patches.iter().enumerate() {
            for &facet in &patch.members {
                for &next in &self.facets[facet].smooth {
                    if let Some(other) = owner[next].filter(|&other| other != index) {
                        pairs.insert((index, other));
                    }
                }
            }
        }
        pairs
    }

    fn sampled(&self, members: &BTreeSet<usize>) -> Vec<V3> {
        let points = self.points(members.iter());
        let stride = points.len().div_ceil(FIT_SAMPLES).max(1);
        points.into_iter().step_by(stride).collect()
    }

    /// The patch of all `parts` on a shape near `shape`.
    fn whole(&self, patches: &[Patch], parts: &[usize], shape: Shape) -> Option<Patch> {
        let members: BTreeSet<usize> = parts
            .iter()
            .flat_map(|&part| patches[part].members.iter().copied())
            .collect();
        let start = *members.first()?;
        let shape = shape.refined(&self.sampled(&members));
        self.checked(start, shape, members)
    }

    fn replace(
        patches: &mut Vec<Patch>,
        owner: &mut [Option<usize>],
        parts: &[usize],
        whole: Patch,
    ) {
        for &part in parts {
            patches[part].members.clear();
        }
        for &facet in &whole.members {
            owner[facet] = Some(patches.len());
        }
        patches.push(whole);
    }

    /// Joins cylinders that are slices of one torus. Returns whether it joined any.
    fn join_slices(&self, patches: &mut Vec<Patch>, owner: &mut [Option<usize>]) -> bool {
        let pairs = self.neighbours(patches, owner);
        let mut joined = false;
        for &(a, b) in pairs.iter().filter(|(a, b)| a < b) {
            let Some(shape) = self.torus_of(&patches[a], &patches[b]) else {
                continue;
            };
            let fits = |patch: &Patch| {
                patch
                    .members
                    .iter()
                    .all(|&facet| self.off(&shape, facet) <= FIT_TOLERANCE_MM)
            };
            let mut parts = vec![a, b];
            let mut pending = VecDeque::from([a, b]);
            while let Some(part) = pending.pop_front() {
                for &(_, next) in pairs.range((part, 0)..=(part, usize::MAX)) {
                    if !parts.contains(&next)
                        && !patches[next].members.is_empty()
                        && fits(&patches[next])
                    {
                        parts.push(next);
                        pending.push_back(next);
                    }
                }
            }
            if let Some(whole) = self.whole(patches, &parts, shape) {
                Self::replace(patches, owner, &parts, whole);
                joined = true;
            }
        }
        joined
    }

    /// The torus that two neighbour cylinders of one radius are slices of.
    fn torus_of(&self, a: &Patch, b: &Patch) -> Option<Shape> {
        let (
            Shape::Cylinder {
                origin: from,
                axis: along,
                radius: one,
            },
            Shape::Cylinder {
                origin: to,
                axis: next,
                radius: two,
            },
        ) = (a.shape, b.shape)
        else {
            return None;
        };
        if a.members.is_empty() || b.members.is_empty() || (one - two).abs() > SLICE_RADIUS * one {
            return None;
        }
        let normal = cross(along, next);
        if norm(normal) < SLICE_ANGLE {
            return None;
        }
        let axis = unit(normal)?;
        let middle = |patch: &Patch, origin: V3, axis: V3| {
            let points = self.points(patch.members.iter());
            let (low, high) = points
                .iter()
                .map(|&p| about(p, origin, axis).0)
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), h| {
                    (low.min(h), high.max(h))
                });
            add(origin, scale(axis, f64::midpoint(low, high)))
        };
        let (first, second) = (middle(a, from, along), middle(b, to, next));
        // The planes across both slices meet in the axis of the torus.
        let toward = cross(axis, along);
        let share = dot(toward, next);
        if share.abs() < SLICE_ANGLE {
            return None;
        }
        let reach = dot(sub(second, first), next) / share;
        let center = add(first, scale(toward, reach));
        let mut points = self.points(a.members.iter());
        points.extend(self.points(b.members.iter()));
        revolved(center, axis, &points, FIT_TOLERANCE_MM)
            .or_else(|| {
                Some(Shape::Torus {
                    center,
                    axis,
                    major: reach.abs(),
                    minor: one,
                })
            })
            .map(|shape| shape.refined(&points))
            .filter(|shape| {
                matches!(shape, Shape::Torus { .. }) && shape.worst(&points) <= FIT_TOLERANCE_MM
            })
    }

    /// Joins a patch to a larger neighbour whose shape also fits it. Returns
    /// whether it joined any.
    fn join_patches(&self, patches: &mut Vec<Patch>, owner: &mut [Option<usize>]) -> bool {
        let pairs = self.neighbours(patches, owner);
        let mut joined = false;
        for (large, small) in pairs {
            let (one, two) = (&patches[large], &patches[small]);
            if one.members.len() < two.members.len()
                || two.members.is_empty()
                || !two
                    .members
                    .iter()
                    .all(|&facet| self.off(&one.shape, facet) <= FIT_TOLERANCE_MM)
            {
                continue;
            }
            if let Some(whole) = self.whole(patches, &[large, small], one.shape) {
                Self::replace(patches, owner, &[large, small], whole);
                joined = true;
            }
        }
        joined
    }

    /// Moves facets at the border of a patch to the neighbour that is closer,
    /// and gives free facets to a patch that fits them. Returns whether it moved
    /// any.
    fn move_facets(&mut self, patches: &mut [Patch], owner: &mut [Option<usize>]) -> bool {
        let mut pending: VecDeque<usize> = (0..self.facets.len()).collect();
        // Each facet comes up four times on average.
        let mut steps = std::iter::repeat_n(0..self.facets.len(), 4).flatten();
        let mut moved = false;
        while let Some(facet) = pending.pop_front() {
            if steps.next().is_none() {
                break;
            }
            let mut around: Vec<usize> = self.facets[facet]
                .smooth
                .iter()
                .filter_map(|&next| owner[next])
                .filter(|&patch| Some(patch) != owner[facet])
                .collect();
            around.sort_unstable();
            around.dedup();
            let here = owner[facet].map_or(f64::INFINITY, |patch| {
                self.off(&patches[patch].shape, facet)
            });
            let best = around
                .into_iter()
                .filter(|&patch| {
                    let shape = &patches[patch].shape;
                    self.side(shape, facet)
                        .is_some_and(|side| self.holds(shape, facet, side, FIT_TOLERANCE_MM))
                })
                .map(|patch| (self.off(&patches[patch].shape, facet), patch))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((there, patch)) = best else {
                continue;
            };
            if 4.0 * there + 0.01 * self.noise >= here {
                continue;
            }
            if let Some(before) = owner[facet] {
                patches[before].members.remove(&facet);
            }
            patches[patch].members.insert(facet);
            owner[facet] = Some(patch);
            self.taken[facet] = true;
            moved = true;
            pending.extend(self.facets[facet].smooth.iter().copied());
        }
        moved
    }
}
