// SPDX-License-Identifier: Apache-2.0
//! The faces of a sketch's arrangement, and the faces a profile takes.
//!
//! The pieces of the sketch's curves are the edges of a planar graph whose
//! joints are their ends. An edge with the same face on both sides bounds
//! nothing and leaves the graph. A ring of the rest runs with its face on its
//! left; the ring around a connected part of the graph from outside is a hole
//! of the face that holds the part.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::f64::consts::{PI, TAU};

use super::{distance, Arrangement, Curve, Nearness, Projected, Slot, UNREAD_CURVE};
use crate::design::ids::SketchEntityId;
use crate::design::ops::sketch::{Sketch, SketchLoop};
use crate::design::options::{LoopNesting, ProfileRef};
use crate::design::selection::{BoundaryUse, Fragment, PickTarget, Picked, Picks, SketchRegion};
use crate::disjoint_set::{roots, union_to_least};
use crate::math::point_grid::PointGrid;
use crate::math::portable::Portable;
use crate::math::Point2;
use crate::numeric::planar::segment::point_chord_distance;
use crate::numeric::planar::{merged_bounds, point_in_box};

// resource-cap: MAX_SKETCH_PIECES = 4
const MAX_SKETCH_PIECES: usize = 16384;

const NO_PROFILE: &str = "the profile is not a selection of the curves or regions of one sketch";
pub(super) const LOOPS_MEET: &str =
    "loops of the profile meet, and whether one bounds a hole in the other is not established";
const NO_REGION: &str = "a ring of the region bounds no faces of the sketch";

/// One use of a piece of a curve in a ring of a face.
#[derive(Debug, Clone, PartialEq, Eq, cadmpeg_derive::New)]
pub struct FaceUse {
    /// The entity.
    pub entity: SketchEntityId,
    /// The piece of the entity. `None` is an entity of one piece.
    pub fragment: Option<Fragment>,
    /// Whether the ring runs the piece against the entity's direction.
    pub reversed: bool,
    /// Whether a piece of another entity runs along this one. The use names
    /// the entity that comes first in the sketch.
    pub doubled: bool,
}

/// A face of the arrangement: an outer ring that runs counterclockwise about
/// the sketch normal and hole rings that run clockwise.
#[derive(Debug, Clone, PartialEq, Eq, cadmpeg_derive::New)]
pub struct Face {
    /// The outer ring.
    pub outer: Vec<FaceUse>,
    /// The hole rings.
    pub holes: Vec<Vec<FaceUse>>,
    /// Whether a ring of the face passes one point twice.
    pub pinched: bool,
    /// The curves that run inside the face and bound nothing there: an open
    /// curve, or the part of one that ends inside.
    pub open: BTreeSet<SketchEntityId>,
}

/// A closed loop of whole curves, none of which another loop holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, cadmpeg_derive::New)]
pub struct WholeLoop<'a> {
    /// The uses of the loop, counterclockwise about the sketch normal.
    pub uses: &'a [FaceUse],
    /// The next loop around this one, by its position among the loops.
    pub parent: Option<usize>,
}

/// The bounded faces of an arrangement and their neighbours.
#[derive(Debug, Clone)]
pub struct Faces {
    bounded: Vec<Face>,
    pinched_outside: bool,
    edges: Vec<Border>,
    pieces: Vec<Vec<Option<usize>>>,
    ends: Vec<[usize; 2]>,
}

#[derive(Debug, Clone, Copy)]
struct Border {
    sides: [Option<usize>; 2],
    joints: [usize; 2],
}

fn node(face: Option<usize>) -> usize {
    face.map_or(0, |face| face + 1)
}

impl Faces {
    /// The bounded faces.
    pub fn faces(&self) -> &[Face] {
        &self.bounded
    }

    /// Whether a ring of the unbounded face passes one point twice, as where
    /// two outlines side by side touch at a point.
    pub fn pinched_outside(&self) -> bool {
        self.pinched_outside
    }

    fn around(&self) -> Vec<Vec<(usize, usize)>> {
        let mut around = vec![Vec::new(); self.bounded.len() + 1];
        for (at, edge) in self.edges.iter().enumerate() {
            let [left, right] = edge.sides.map(node);
            around[left].push((at, right));
            around[right].push((at, left));
        }
        around
    }

    fn inside(&self, edges: &BTreeSet<usize>) -> Projected<BTreeSet<usize>> {
        let around = self.around();
        let mut inside = vec![None; around.len()];
        inside[0] = Some(false);
        let mut open = VecDeque::from([(0, false)]);
        while let Some((face, within)) = open.pop_front() {
            for (edge, other) in &around[face] {
                let expected = within != edges.contains(edge);
                match inside[*other] {
                    None => {
                        inside[*other] = Some(expected);
                        open.push_back((*other, expected));
                    }
                    Some(known) if known != expected => return Err(NO_REGION),
                    Some(_) => {}
                }
            }
        }
        Ok((0..self.bounded.len())
            .filter(|face| inside[node(Some(*face))] == Some(true))
            .collect())
    }

    fn loops(&self, curves: &BTreeSet<usize>) -> Vec<BTreeSet<usize>> {
        let mut beside = BTreeMap::<usize, Vec<(usize, usize)>>::new();
        for curve in curves {
            let [start, end] = self.ends[*curve];
            beside.entry(start).or_default().push((*curve, end));
            beside.entry(end).or_default().push((*curve, start));
        }
        let mut reached = BTreeMap::<usize, (usize, Option<(usize, usize)>)>::new();
        let mut closing = curves.clone();
        for root in beside.keys() {
            if reached.contains_key(root) {
                continue;
            }
            reached.insert(*root, (0, None));
            let mut open = VecDeque::from([(*root, 0)]);
            while let Some((joint, depth)) = open.pop_front() {
                for (curve, other) in &beside[&joint] {
                    if let Entry::Vacant(entry) = reached.entry(*other) {
                        entry.insert((depth + 1, Some((*curve, joint))));
                        closing.remove(curve);
                        open.push_back((*other, depth + 1));
                    }
                }
            }
        }
        let mut sets = (0..self.ends.len()).collect::<Vec<_>>();
        let mut closed = closing.clone();
        for curve in closing {
            let mut ends = self.ends[curve].map(|end| (end, reached[&end]));
            while ends[0].0 != ends[1].0 {
                let farther = usize::from(ends[1].1 .0 > ends[0].1 .0);
                let Some((step, from)) = ends[farther].1 .1 else {
                    break;
                };
                closed.insert(step);
                union_to_least(&mut sets, curve, step);
                ends[farther] = (from, reached[&from]);
            }
        }
        let sets = roots(sets);
        let mut loops = BTreeMap::<usize, BTreeSet<usize>>::new();
        for curve in closed {
            loops
                .entry(sets[curve])
                .or_default()
                .extend(self.pieces[curve].iter().flatten());
        }
        loops.into_values().collect()
    }

    fn met_inside(&self, curves: &BTreeSet<usize>, parts: &[usize]) -> bool {
        let mut by_part = BTreeMap::<usize, Vec<_>>::new();
        for edges in self.loops(curves) {
            if let Some(&first) = edges.first() {
                by_part
                    .entry(parts[self.edges[first].joints[0]])
                    .or_default()
                    .push(edges);
            }
        }
        by_part.retain(|_, loops| loops.len() > 1);
        if by_part.is_empty() {
            return false;
        }
        let around = self.around();
        let mut blocked = vec![0; self.edges.len()];
        let mut outside = vec![0; around.len()];
        let mut open = VecDeque::new();
        let mut epoch = 0;
        for loops in by_part.into_values() {
            let mut by_face = BTreeMap::<usize, Vec<usize>>::new();
            let mut counts = Vec::<(usize, usize, usize)>::new();
            let mut empty = false;
            for edges in loops {
                epoch += 1;
                for &edge in &edges {
                    blocked[edge] = epoch;
                }
                outside[0] = epoch;
                open.push_back(0);
                while let Some(face) = open.pop_front() {
                    for (edge, other) in &around[face] {
                        if outside[*other] != epoch && blocked[*edge] != epoch {
                            outside[*other] = epoch;
                            open.push_back(*other);
                        }
                    }
                }
                let inside: Vec<_> = outside
                    .iter()
                    .enumerate()
                    .filter_map(|(face, &seen)| (seen != epoch).then_some(face))
                    .collect();
                let size = inside.len();
                if size == 0 {
                    if !by_face.is_empty() {
                        return true;
                    }
                    empty = true;
                    continue;
                }
                if empty {
                    return true;
                }
                for face in inside {
                    let prior = by_face.entry(face).or_default();
                    for &id in prior.iter() {
                        let (length, stamp, hits) = &mut counts[id];
                        if *stamp != epoch {
                            *stamp = epoch;
                            *hits = 0;
                        }
                        *hits += 1;
                        if *length != size && *hits == size.min(*length) {
                            return true;
                        }
                    }
                    prior.push(counts.len());
                }
                counts.push((size, epoch, 0));
            }
        }
        false
    }

    fn nested(&self, curves: &BTreeSet<usize>) -> Projected<(Vec<BTreeSet<usize>>, bool)> {
        let mut taken = vec![false; self.edges.len()];
        for edge in curves
            .iter()
            .flat_map(|curve| &self.pieces[*curve])
            .flatten()
        {
            taken[*edge] = true;
        }
        let mut cells = (0..=self.bounded.len()).collect::<Vec<_>>();
        for (at, edge) in self.edges.iter().enumerate() {
            if !taken[at] {
                let [left, right] = edge.sides.map(node);
                union_to_least(&mut cells, left, right);
            }
        }
        let cells = roots(cells);
        let joints = self.edges.iter().flat_map(|edge| edge.joints).max();
        let mut parts = (0..joints.map_or(0, |last| last + 1)).collect::<Vec<_>>();
        let separating = self
            .edges
            .iter()
            .enumerate()
            .filter(|(at, _)| taken[*at])
            .map(|(_, edge)| (edge, edge.sides.map(|side| cells[node(side)])))
            .filter(|(_, [left, right])| left != right)
            .collect::<Vec<_>>();
        for (edge, _) in &separating {
            union_to_least(&mut parts, edge.joints[0], edge.joints[1]);
        }
        let parts = roots(parts);
        if self.met_inside(curves, &parts) {
            return Err(LOOPS_MEET);
        }
        let mut beside = BTreeMap::<usize, BTreeSet<usize>>::new();
        let mut within = BTreeMap::<usize, BTreeSet<usize>>::new();
        for (edge, sides) in &separating {
            let part = parts[edge.joints[0]];
            for side in sides {
                beside.entry(part).or_default().insert(*side);
                within.entry(*side).or_default().insert(part);
            }
        }
        let outside = cells[node(None)];
        let mut region = BTreeMap::from([(outside, false)]);
        let mut open = VecDeque::from([(outside, false)]);
        let mut island = false;
        while let Some((cell, taken)) = open.pop_front() {
            for part in within.get(&cell).into_iter().flatten() {
                for inner in beside.remove(part).into_iter().flatten() {
                    if let Entry::Vacant(region) = region.entry(inner) {
                        region.insert(!taken);
                        island |= !taken && cell != outside;
                        open.push_back((inner, !taken));
                    }
                }
            }
        }
        let mut regions = BTreeMap::<usize, BTreeSet<usize>>::new();
        for face in 0..self.bounded.len() {
            let cell = cells[node(Some(face))];
            if region.get(&cell) == Some(&true) {
                regions.entry(cell).or_default().insert(face);
            }
        }
        Ok((regions.into_values().collect(), island))
    }
}

struct Edge {
    curve: usize,
    fragment: Option<Fragment>,
    range: [f64; 2],
    joints: [usize; 2],
    doubled: bool,
}

impl Edge {
    fn middle(&self, curve: &Curve) -> Point2 {
        curve.point_at(f64::midpoint(self.range[0], self.range[1]))
    }
}

fn run_along((edge, curve): (&Edge, &Curve), (other, held): (&Edge, &Curve), near: f64) -> bool {
    let (middle, along) = (edge.middle(curve), other.middle(held));
    distance(along, middle) <= near
        || match (curve, held) {
            (Curve::Spline(spans), _) => spans.passes(edge.range, along, near),
            (_, Curve::Spline(spans)) => spans.passes(other.range, middle, near),
            _ => false,
        }
}

struct Graph<'a> {
    arrangement: &'a Arrangement,
    edges: Vec<Edge>,
    /// The halves that leave each joint, counterclockwise.
    leaving: Vec<Vec<usize>>,
}

struct Pieces {
    edges: Vec<Vec<Option<usize>>>,
    ends: Vec<[usize; 2]>,
}

/// A closed walk of halves, each followed by the next one clockwise at its
/// end, so that the walk has its face on its left.
struct Walk {
    halves: Vec<usize>,
    doubled_area: f64,
    bounds: [Point2; 2],
}

const HEADING_STEPS: u32 = 16;

fn parameter_away(curve: &Curve, start: Point2, away: f64, near: f64, far: f64) -> f64 {
    let (mut near, mut far) = (near, far);
    for _ in 0..54 {
        let middle = 0.5 * (near + far);
        if distance(start, curve.point_at(middle)) >= away {
            far = middle;
        } else {
            near = middle;
        }
    }
    0.5 * (near + far)
}

fn first_away(curve: &Curve, start: Point2, away: f64, [from, to]: [f64; 2]) -> f64 {
    let mut near = from;
    let mut far = to;
    for step in 1..=HEADING_STEPS {
        let at = from + (to - from) * (f64::from(step) / f64::from(HEADING_STEPS));
        if distance(start, curve.point_at(at)) >= away {
            far = at;
            break;
        }
        near = at;
    }
    parameter_away(curve, start, away, near, far)
}

impl Curve {
    fn stations(&self, [from, to]: [f64; 2]) -> Vec<f64> {
        let span = to - from;
        match self {
            Self::EllipticalArc { .. } | Self::Ellipse { .. } => [0.25, 0.5, 0.75, 1.0]
                .into_iter()
                .map(|fraction| from + fraction * span)
                .chain((span.abs() > PI).then(|| from + PI.copysign(span)))
                .collect(),
            _ => (1..=HEADING_STEPS)
                .map(|step| from + span * (f64::from(step) / f64::from(HEADING_STEPS)))
                .collect(),
        }
    }

    fn reach(&self, [from, to]: [f64; 2]) -> f64 {
        match self {
            Self::Line { .. } => distance(self.point_at(from), self.point_at(to)),
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => {
                2.0 * radius * ((to - from).min(PI) / 2.0).portable_sin()
            }
            Self::EllipticalArc { .. } | Self::Ellipse { .. } | Self::Spline(_) => {
                let start = self.point_at(from);
                self.stations([from, to])
                    .into_iter()
                    .map(|at| distance(start, self.point_at(at)))
                    .fold(0.0_f64, f64::max)
            }
        }
    }

    fn heading(&self, [from, to]: [f64; 2], away: f64) -> f64 {
        let start = self.point_at(from);
        let at = match self {
            Self::Line { .. } => to,
            Self::Arc { radius, .. } | Self::Circle { radius, .. } => {
                let turn = 2.0 * (away / (2.0 * radius)).min(1.0).portable_asin();
                from + turn.copysign(to - from)
            }
            Self::EllipticalArc { .. } | Self::Ellipse { .. } => {
                let farthest = self
                    .stations([from, to])
                    .into_iter()
                    .max_by(|left, right| {
                        distance(start, self.point_at(*left))
                            .total_cmp(&distance(start, self.point_at(*right)))
                    })
                    .unwrap_or(to);
                first_away(self, start, away, [from, farthest])
            }
            Self::Spline(_) => first_away(self, start, away, [from, to]),
        };
        let end = self.point_at(at);
        (end.v - start.v).portable_atan2(end.u - start.u)
    }

    fn turned(&self, [from, to]: [f64; 2], at: Point2, near: Nearness) -> f64 {
        let angle = |parameter: f64| {
            let point = self.point_at(parameter);
            (point.v - at.v).portable_atan2(point.u - at.u)
        };
        let inside = match *self {
            Self::Spline(ref spans) => return spans.turned(from, to, at),
            Self::Arc { center, radius, .. } | Self::Circle { center, radius } => {
                distance(center, at) < radius
            }
            Self::EllipticalArc {
                center,
                major: [ux, uy],
                radii: [a, b],
                ..
            }
            | Self::Ellipse {
                center,
                major: [ux, uy],
                radii: [a, b],
            } => {
                let du = at.u - center.u;
                let dv = at.v - center.v;
                let x = (du * ux + dv * uy) / a;
                let y = (-du * uy + dv * ux) / b;
                x * x + y * y < 1.0
            }
            Self::Line { .. } => false,
        };
        let swept = (angle(to) - angle(from)).rem_euclid(TAU);
        if inside {
            if self.full_turn((to - from).abs(), near) {
                TAU.copysign(to - from)
            } else if to > from {
                swept
            } else {
                swept - TAU
            }
        } else if swept > PI {
            swept - TAU
        } else {
            swept
        }
    }
}

/// Whether two headings, in radians, cannot be told apart.
fn same_heading(one: f64, other: f64) -> bool {
    let turn = (one - other).rem_euclid(TAU);
    turn.min(TAU - turn) <= 64.0 * f64::EPSILON
}

impl<'a> Graph<'a> {
    fn new(arrangement: &'a Arrangement) -> Projected<(Self, Pieces)> {
        let mut found = Vec::new();
        let near = arrangement.near;
        for (at, curve) in arrangement.curves.iter().enumerate() {
            if arrangement.known_cuts(at).lost {
                continue;
            }
            for piece in arrangement.pieces(at)? {
                if found.len() >= MAX_SKETCH_PIECES {
                    return Err("the sketch holds more pieces of curves than faces are made from");
                }
                found.push((at, curve, piece));
            }
        }
        let ends = found
            .iter()
            .flat_map(|(_, curve, piece)| [piece.from, piece.to].map(|at| curve.point_at(at)))
            .chain(arrangement.short.iter().flatten().copied());
        let joints = PointGrid::<_, 2>::of(near.gap, ends).joints();
        let mut edges = Vec::<Edge>::new();
        let mut between = BTreeMap::<[usize; 2], Vec<usize>>::new();
        let mut pieces = Pieces {
            edges: vec![Vec::new(); arrangement.curves.len()],
            ends: vec![[0; 2]; arrangement.curves.len()],
        };
        for (at, (index, curve, piece)) in found.into_iter().enumerate() {
            let edge = Edge {
                curve: index,
                fragment: piece.fragment,
                range: [piece.from, piece.to],
                joints: [joints[2 * at], joints[2 * at + 1]],
                doubled: false,
            };
            let [first, last] = edge.joints;
            if pieces.edges[index].is_empty() {
                pieces.ends[index][0] = first;
            }
            pieces.ends[index][1] = last;
            if first == last && curve.reach(edge.range) <= near.gap {
                pieces.edges[index].push(None);
                continue;
            }
            let beside = between
                .entry([first.min(last), first.max(last)])
                .or_default();
            let same = beside.iter().copied().find(|other| {
                let other = &edges[*other];
                let held = &arrangement.curves[other.curve];
                run_along((&edge, curve), (other, held), near.gap)
            });
            pieces.edges[index].push(Some(same.unwrap_or(edges.len())));
            match same {
                Some(same) => edges[same].doubled = true,
                None => {
                    beside.push(edges.len());
                    edges.push(edge);
                }
            }
        }
        let mut graph = Self {
            arrangement,
            edges,
            leaving: Vec::new(),
        };
        graph.leaving = graph.order()?;
        Ok((graph, pieces))
    }

    fn curve(&self, half: usize) -> &'a Curve {
        &self.arrangement.curves[self.edges[half / 2].curve]
    }

    fn range(&self, half: usize) -> [f64; 2] {
        let [from, to] = self.edges[half / 2].range;
        if half.is_multiple_of(2) {
            [from, to]
        } else {
            [to, from]
        }
    }

    fn start(&self, half: usize) -> usize {
        self.edges[half / 2].joints[half % 2]
    }

    fn ends(&self, half: usize) -> (Point2, Point2) {
        let [from, to] = self.range(half);
        let curve = self.curve(half);
        (curve.point_at(from), curve.point_at(to))
    }

    /// The halves that leave each joint, counterclockwise by where they leave
    /// a circle about the joint that each of them crosses once.
    fn order(&self) -> Projected<Vec<Vec<usize>>> {
        let mut leaving = BTreeMap::<usize, Vec<usize>>::new();
        for half in 0..2 * self.edges.len() {
            leaving.entry(self.start(half)).or_default().push(half);
        }
        let count = leaving.keys().next_back().map_or(0, |last| last + 1);
        (0..count)
            .map(|joint| {
                let halves = leaving.remove(&joint).unwrap_or_default();
                let away = self.away(&halves);
                let mut halves = halves
                    .into_iter()
                    .map(|half| (self.curve(half).heading(self.range(half), away), half))
                    .collect::<Vec<_>>();
                halves.sort_by(|left, right| left.0.total_cmp(&right.0).then(left.1.cmp(&right.1)));
                // Two halves have one order about a joint; more do not where
                // two of them cannot be told apart.
                let mut beside = halves.iter().zip(halves.iter().cycle().skip(1));
                if halves.len() > 2 && beside.any(|(one, next)| same_heading(one.0, next.0)) {
                    return Err("two pieces of curves leave a joint in an order that is not told");
                }
                Ok(halves.into_iter().map(|(_, half)| half).collect())
            })
            .collect()
    }

    fn away(&self, halves: &[usize]) -> f64 {
        halves
            .iter()
            .map(|half| {
                let [from, to] = self.edges[half / 2].range;
                self.curve(*half).reach([from, to])
            })
            .fold(f64::INFINITY, f64::min)
            / 2.0
    }

    fn walks(&self) -> Vec<Walk> {
        let mut next = vec![[None; 2]; self.edges.len()];
        for halves in &self.leaving {
            for (before, half) in halves.iter().zip(halves.iter().cycle().skip(1)) {
                next[half / 2][1 - half % 2] = Some(*before);
            }
        }
        let mut walks = Vec::new();
        for first in 0..2 * next.len() {
            let mut halves = Vec::new();
            let mut at = first;
            while let Some(follows) = next[at / 2][at % 2].take() {
                halves.push(at);
                at = follows;
            }
            let bounds = merged_bounds(
                halves
                    .iter()
                    .map(|half| self.arrangement.boxes[self.edges[half / 2].curve]),
            );
            if let Some(bounds) = bounds {
                let about = self.curve(halves[0]).point_at(self.range(halves[0])[0]);
                walks.push(Walk {
                    doubled_area: halves
                        .iter()
                        .map(|half| {
                            let [from, to] = self.range(*half);
                            self.curve(*half).doubled_area(from, to, about)
                        })
                        .sum(),
                    halves,
                    bounds,
                });
            }
        }
        walks
    }

    fn prune(&mut self) -> Vec<Walk> {
        loop {
            let walks = self.walks();
            let mut of = vec![[0; 2]; self.edges.len()];
            for (at, walk) in walks.iter().enumerate() {
                for half in &walk.halves {
                    of[half / 2][half % 2] = at;
                }
            }
            let mut removed = false;
            for halves in &mut self.leaving {
                halves.retain(|half| {
                    let [along, against] = of[half / 2];
                    let bounds = along != against;
                    removed |= !bounds;
                    bounds
                });
            }
            if !removed {
                return walks;
            }
        }
    }

    fn encloses(&self, walk: &Walk, at: Point2) -> bool {
        let near = self.arrangement.near;
        point_in_box(at, walk.bounds, 2.0 * near.end)
            && walk
                .halves
                .iter()
                .map(|half| self.curve(*half).turned(self.range(*half), at, near))
                .sum::<f64>()
                > PI
    }

    fn ring(&self, walk: &Walk) -> Vec<FaceUse> {
        walk.halves
            .iter()
            .map(|half| {
                let edge = &self.edges[half / 2];
                FaceUse {
                    fragment: edge.fragment,
                    ..FaceUse::new(
                        self.arrangement.entities[edge.curve].clone(),
                        half % 2 == 1,
                        edge.doubled,
                    )
                }
            })
            .collect()
    }

    fn pinched(&self, walk: &Walk) -> bool {
        let mut passed = BTreeSet::new();
        !walk
            .halves
            .iter()
            .all(|half| passed.insert(self.start(*half)))
    }
}

impl Sketch {
    /// The boundary of a loop-index pick, in the sketch's stored loop order
    /// for each ring and the pick's order for its holes (§6.1).
    ///
    /// # Errors
    ///
    /// A selected index is repeated, absent, unread, or has no boundary.
    pub fn loop_region(&self, outer: u32, holes: &[u32]) -> Projected<SketchRegion> {
        let mut selected = BTreeSet::new();
        let mut boundary = |index: u32| {
            if !selected.insert(index) {
                return Err("a profile names the same sketch loop twice");
            }
            match usize::try_from(index).ok().and_then(|i| self.loops.get(i)) {
                Some(SketchLoop::Boundary(ring)) if !ring.is_empty() => Ok(ring.clone()),
                Some(SketchLoop::Boundary(_)) => Err("a selected sketch loop is empty"),
                Some(SketchLoop::Unread) => Err("a selected sketch loop is unread"),
                None => Err("a profile names a missing sketch loop"),
            }
        };
        Ok(SketchRegion {
            outer: boundary(outer)?,
            holes: holes
                .iter()
                .copied()
                .map(boundary)
                .collect::<Projected<_>>()?,
            ..SketchRegion::new()
        })
    }
}

impl Arrangement {
    /// The faces that the curves that are read bound, and their pieces
    /// among those curves. A curve that is not read, or that has a crossing
    /// that is not found, may divide a face.
    ///
    /// # Errors
    ///
    /// The sketch holds more pieces of curves than faces are made from.
    pub fn faces(&self) -> Projected<&Faces> {
        self.faces
            .get_or_init(|| self.find_faces())
            .as_ref()
            .map_err(|reason| *reason)
    }

    /// The edge of each piece of `entity`, in piece order: pieces that run
    /// along each other have one edge, and a piece that bounds no face of
    /// the curves that are read has none.
    ///
    /// # Errors
    ///
    /// The entity is no curve that is read, or the sketch has no faces, as
    /// [`Self::faces`] says.
    pub fn borders(&self, entity: &SketchEntityId) -> Projected<&[Option<usize>]> {
        let curve = self.slot(entity)?;
        Ok(&self.faces()?.pieces[curve])
    }

    /// The loops that the curves close into, where each curve runs whole in
    /// one loop. `None` where a curve is not read, closes no loop, or crosses
    /// or repeats another, or where two loops touch in a face that a loop
    /// bounds. [`Faces::pinched_outside`] tells whether loops touch outside
    /// all others.
    pub fn whole_loops(&self) -> Option<Vec<WholeLoop<'_>>> {
        let faces = self.faces().ok()?.faces();
        if !(self.unread.is_empty() && self.short.is_empty()) {
            return None;
        }
        let mut loop_of = BTreeMap::new();
        for (at, face) in faces.iter().enumerate() {
            if face.pinched || !face.open.is_empty() {
                return None;
            }
            for usage in &face.outer {
                if usage.fragment.is_some()
                    || usage.doubled
                    || loop_of.insert(&usage.entity, at).is_some()
                {
                    return None;
                }
            }
        }
        if loop_of.len() != self.curves.len() {
            return None;
        }
        let mut loops = faces
            .iter()
            .map(|face| WholeLoop::new(&face.outer))
            .collect::<Vec<_>>();
        for (at, face) in faces.iter().enumerate() {
            for usage in face.holes.iter().flatten() {
                loops[*loop_of.get(&usage.entity)?].parent = Some(at);
            }
        }
        Some(loops)
    }

    fn every_curve_is_read(&self) -> bool {
        self.unread.is_empty() && (0..self.curves.len()).all(|curve| !self.known_cuts(curve).lost)
    }
}

fn is_line(curve: &Curve) -> bool {
    matches!(curve, Curve::Line { .. })
}

fn on_listed_segment(ha: Point2, hb: Point2, from: Point2, to: Point2, tol: f64) -> bool {
    let dir = (to.u - from.u) * (hb.u - ha.u) + (to.v - from.v) * (hb.v - ha.v);
    dir > 0.0
        && point_chord_distance(ha, (from, to)) <= tol
        && point_chord_distance(hb, (from, to)) <= tol
}

impl Arrangement {
    /// The ordered line pieces that complete a pre-listed open chain of
    /// directed line segments into the simple closed face on the chain's left,
    /// walking counterclockwise. Returns `Ok(None)` when any curve is unread or
    /// lost, or when the chain cannot be closed uniquely by unused, non-doubled
    /// lines without corner ties, pinching, holes, or non-line curves inside
    /// that face.
    ///
    /// # Errors
    ///
    /// The sketch holds more pieces of curves than faces are made from.
    pub fn complete_chain(
        &self,
        listed: &[(&SketchEntityId, [Point2; 2])],
    ) -> Projected<Option<Vec<(SketchEntityId, Point2, Point2)>>> {
        if listed.is_empty() || !self.every_curve_is_read() {
            return Ok(None);
        }
        let listed_ids: BTreeSet<&SketchEntityId> = listed.iter().map(|(id, _)| *id).collect();
        let (mut graph, pieces) = Graph::new(self)?;
        let walks = graph.prune();
        let faces = self.build_faces(&graph, &walks, pieces);
        let gap = self.near.gap;
        let outer = walks
            .iter()
            .filter(|walk| walk.doubled_area > 0.0)
            .enumerate();
        for (face_idx, walk) in outer {
            let Some((start_pos, matched)) = self.match_listed(&graph, walk, listed, gap) else {
                continue;
            };
            let face = &faces.bounded[face_idx];
            if face.pinched
                || !face.holes.is_empty()
                || face.open.iter().any(|id| {
                    matches!(
                        self.slots.get(id),
                        Some(Slot::Curve(index)) if !is_line(&self.curves[*index])
                    )
                })
            {
                return Ok(None);
            }
            let len = walk.halves.len();
            let mut closing = Vec::with_capacity(len - matched);
            for offset in matched..len {
                let pos = (start_pos + offset) % len;
                let half = walk.halves[pos];
                let back = walk.halves[(pos + len - 1) % len] ^ 1;
                let edge = &graph.edges[half / 2];
                let entity = &self.entities[edge.curve];
                if !is_line(graph.curve(half)) || edge.doubled || listed_ids.contains(entity) {
                    return Ok(None);
                }
                let joint = graph.start(half);
                let away = graph.away(&graph.leaving[joint]);
                let heading = graph.curve(half).heading(graph.range(half), away);
                let (ha, hb) = graph.ends(half);
                let tied = graph.leaving[joint].iter().copied().any(|other| {
                    if other == half || other == back {
                        return false;
                    }
                    let other_heading = graph.curve(other).heading(graph.range(other), away);
                    distance(graph.ends(other).1, hb) > gap && same_heading(other_heading, heading)
                });
                if tied {
                    return Ok(None);
                }
                closing.push((entity.clone(), ha, hb));
            }
            return Ok(Some(closing));
        }
        Ok(None)
    }

    fn match_listed(
        &self,
        graph: &Graph<'_>,
        walk: &Walk,
        listed: &[(&SketchEntityId, [Point2; 2])],
        gap: f64,
    ) -> Option<(usize, usize)> {
        let len = walk.halves.len();
        let start_pos = (0..len).find(|&pos| {
            let half = walk.halves[pos];
            let (ha, hb) = graph.ends(half);
            is_line(graph.curve(half))
                && &self.entities[graph.edges[half / 2].curve] == listed[0].0
                && distance(ha, listed[0].1[0]) <= gap
                && on_listed_segment(ha, hb, listed[0].1[0], listed[0].1[1], gap)
        })?;
        let (mut listed_idx, mut matched) = (0, 0);
        while matched < len && listed_idx < listed.len() {
            let half = walk.halves[(start_pos + matched) % len];
            let (ha, hb) = graph.ends(half);
            let (seg_id, [from, to]) = listed[listed_idx];
            if !is_line(graph.curve(half))
                || &self.entities[graph.edges[half / 2].curve] != seg_id
                || !on_listed_segment(ha, hb, from, to, gap)
            {
                break;
            }
            matched += 1;
            if distance(hb, to) <= gap {
                listed_idx += 1;
            }
        }
        (listed_idx == listed.len() && matched < len).then_some((start_pos, matched))
    }

    fn find_faces(&self) -> Projected<Faces> {
        let (mut graph, pieces) = Graph::new(self)?;
        let walks = graph.prune();
        Ok(self.build_faces(&graph, &walks, pieces))
    }

    fn build_faces(&self, graph: &Graph<'_>, walks: &[Walk], pieces: Pieces) -> Faces {
        let mut parts = (0..graph.leaving.len()).collect::<Vec<_>>();
        for walk in walks {
            for half in &walk.halves {
                union_to_least(&mut parts, graph.start(*half), graph.start(half ^ 1));
            }
        }
        let parts = roots(parts);
        let part = |walk: &Walk| parts[graph.start(walk.halves[0])];
        let outer = walks
            .iter()
            .filter(|walk| walk.doubled_area > 0.0)
            .collect::<Vec<_>>();
        let mut faces = outer
            .iter()
            .map(|walk| Face {
                outer: graph.ring(walk),
                ..Face::new(graph.pinched(walk))
            })
            .collect::<Vec<_>>();
        let mut side = vec![[None; 2]; graph.edges.len()];
        for (face, walk) in outer.iter().enumerate() {
            for half in &walk.halves {
                side[half / 2][half % 2] = Some(face);
            }
        }
        let Nearness { end: end_gap, .. } = self.near;
        let mut order: Vec<_> = (0..outer.len()).collect();
        order.sort_unstable_by(|&a, &b| outer[a].bounds[0].u.total_cmp(&outer[b].bounds[0].u));
        let mut high = f64::NEG_INFINITY;
        let prefix: Vec<_> = order
            .iter()
            .map(|&i| {
                high = high.max(outer[i].bounds[1].u);
                high
            })
            .collect();
        let holder = |at: Point2, but: Option<usize>| {
            let end = order.partition_point(|&i| outer[i].bounds[0].u - end_gap <= at.u + end_gap);
            let start = prefix[..end].partition_point(|&high| high + end_gap < at.u - end_gap);
            order[start..end]
                .iter()
                .copied()
                .filter(|&i| Some(part(outer[i])) != but && graph.encloses(outer[i], at))
                .min_by(|&a, &b| {
                    outer[a]
                        .doubled_area
                        .total_cmp(&outer[b].doubled_area)
                        .then(a.cmp(&b))
                })
        };
        let mut pinched_outside = false;
        for walk in walks.iter().filter(|walk| walk.doubled_area <= 0.0) {
            let at = graph
                .curve(walk.halves[0])
                .point_at(graph.range(walk.halves[0])[0]);
            if let Some(face) = holder(at, Some(part(walk))) {
                faces[face].holes.push(graph.ring(walk));
                faces[face].pinched |= graph.pinched(walk);
                for half in &walk.halves {
                    side[half / 2][half % 2] = Some(face);
                }
            } else {
                pinched_outside |= graph.pinched(walk);
            }
        }
        let mut kept = walks
            .iter()
            .flat_map(|walk| &walk.halves)
            .map(|half| half / 2)
            .collect::<Vec<_>>();
        kept.sort_unstable();
        kept.dedup();
        for (at, edge) in graph.edges.iter().enumerate() {
            if kept.binary_search(&at).is_ok() {
                continue;
            }
            let middle = edge.middle(&self.curves[edge.curve]);
            if let Some(face) = holder(middle, None) {
                faces[face].open.insert(self.entities[edge.curve].clone());
            }
        }
        Faces {
            bounded: faces,
            pinched_outside,
            ends: pieces.ends,
            pieces: pieces
                .edges
                .into_iter()
                .map(|edges| {
                    edges
                        .into_iter()
                        .map(|edge| kept.binary_search(&edge?).ok())
                        .collect()
                })
                .collect(),
            edges: kept
                .into_iter()
                .map(|edge| Border {
                    sides: side[edge],
                    joints: graph.edges[edge].joints,
                })
                .collect(),
        }
    }

    /// The faces of each region that `profile` takes, where no loop rule of
    /// its operation says otherwise (§6, "Sources" and "Loops"): each picked
    /// region, and the regions that the loops of the sketch or of the picked
    /// entities bound, nested alternately. Use [`Self::taken_in`] for profiles
    /// that can name a sketch's stored loops.
    ///
    /// # Errors
    ///
    /// The profile is not a list of whole picks of this sketch, a picked
    /// region is no region of it, the sketch is picked and a curve that is
    /// not read can bound a face, or a loop meets one that it lies inside of.
    pub fn taken(&self, profile: &ProfileRef) -> Projected<Vec<BTreeSet<usize>>> {
        Ok(self.taken_with_inventory(profile, None)?.0)
    }

    /// As [`Self::taken`], resolving loop indices against `sketch` rather
    /// than the faces inferred from its curves.
    ///
    /// # Errors
    ///
    /// The sketch is not this arrangement's, a selected loop has no usable
    /// boundary, or the profile fails the checks of [`Self::taken`].
    pub fn taken_in(
        &self,
        profile: &ProfileRef,
        sketch: &Sketch,
    ) -> Projected<Vec<BTreeSet<usize>>> {
        if sketch.id != self.sketch {
            return Err(NO_PROFILE);
        }
        Ok(self.taken_with_inventory(profile, Some(sketch))?.0)
    }

    /// The regions a writer with alternating loop nesting can use. A profile
    /// with no island in a hole selects the same material with one level of
    /// holes as it does with alternating nesting, and a whole sketch with one
    /// face and no holes does so at every level.
    ///
    /// # Errors
    ///
    /// The profile fails [`Self::taken_in`] or its nesting rule cannot be
    /// represented by alternating regions.
    pub fn taken_as_alternate(
        &self,
        profile: &ProfileRef,
        sketch: &Sketch,
        nesting: Option<LoopNesting>,
    ) -> Projected<Vec<BTreeSet<usize>>> {
        if sketch.id != self.sketch {
            return Err(NO_PROFILE);
        }
        let (regions, island) = self.taken_with_inventory(profile, Some(sketch))?;
        match nesting {
            None | Some(LoopNesting::Alternate) => Ok(regions),
            Some(LoopNesting::OneLevel) if !island => Ok(regions),
            Some(LoopNesting::EveryLevel)
                if matches!(&profile.picks, Picks::Named(picks)
                    if matches!(picks.as_slice(), [Picked { target: PickTarget::Sketch(_), .. }]))
                    && matches!(self.faces()?.faces(), [face] if face.holes.is_empty()) =>
            {
                Ok(regions)
            }
            _ => Err("the profile's loop nesting is not established as alternating"),
        }
    }

    /// Whether `taken` holds the faces that a name of the whole sketch holds
    /// under the loop rule `named`, so that a target which names only a whole
    /// sketch can state it: every face at every level, else the faces of the
    /// regions that alternate from the outer loops.
    ///
    /// # Errors
    ///
    /// The faces are not established, or a curve that is not read can bound a
    /// face.
    pub fn takes_whole(&self, taken: &[BTreeSet<usize>], named: LoopNesting) -> Projected<bool> {
        let faces = self.faces()?;
        let whole: BTreeSet<usize> = if named == LoopNesting::EveryLevel {
            (0..faces.faces().len()).collect()
        } else {
            if !self.every_curve_is_read() {
                return Err(UNREAD_CURVE);
            }
            let curves = (0..self.curves.len()).collect();
            faces.nested(&curves)?.0.into_iter().flatten().collect()
        };
        Ok(!whole.is_empty() && taken.iter().flatten().copied().collect::<BTreeSet<_>>() == whole)
    }

    fn taken_with_inventory(
        &self,
        profile: &ProfileRef,
        inventory: Option<&Sketch>,
    ) -> Projected<(Vec<BTreeSet<usize>>, bool)> {
        let Picks::Named(members) = &profile.picks else {
            return Err(NO_PROFILE);
        };
        let faces = self.faces()?;
        let mut regions = Vec::new();
        let mut picked = BTreeSet::new();
        for member in members.as_slice() {
            match member {
                Picked {
                    context: Some(_), ..
                }
                | Picked {
                    domain: Some(_), ..
                } => return Err(NO_PROFILE),
                Picked { target, .. } => match target {
                    PickTarget::Sketch(sketch) if *sketch == self.sketch => {
                        if !self.every_curve_is_read() {
                            return Err(UNREAD_CURVE);
                        }
                        picked.extend(0..self.curves.len());
                    }
                    PickTarget::SketchEntity(entity) => {
                        picked.insert(self.slot(entity)?);
                    }
                    PickTarget::SketchRegion { sketch, region } if *sketch == self.sketch => {
                        regions.push(self.enclosed(faces, region)?);
                    }
                    PickTarget::SketchLoopRegion {
                        sketch,
                        outer,
                        holes,
                    } if *sketch == self.sketch => {
                        let region = inventory
                            .ok_or("the profile requires the sketch's loop inventory")?
                            .loop_region(*outer, holes)?;
                        regions.push(self.enclosed(faces, &region)?);
                    }
                    _ => return Err(NO_PROFILE),
                },
            }
        }
        let mut island = false;
        if !picked.is_empty() {
            let (nested, holds_island) = faces.nested(&picked)?;
            regions.extend(nested);
            island = holds_island;
        }
        Ok((regions, island))
    }

    fn enclosed(&self, faces: &Faces, region: &SketchRegion) -> Projected<BTreeSet<usize>> {
        let mut taken = faces.inside(&self.edges(faces, &region.outer)?)?;
        for hole in &region.holes {
            let hole = faces.inside(&self.edges(faces, hole)?)?;
            if !hole.is_subset(&taken) {
                return Err(NO_REGION);
            }
            taken.retain(|face| !hole.contains(face));
        }
        if taken.is_empty() {
            return Err(NO_REGION);
        }
        Ok(taken)
    }

    fn edges(&self, faces: &Faces, ring: &[BoundaryUse]) -> Projected<BTreeSet<usize>> {
        let mut found = BTreeSet::new();
        for usage in ring {
            let curve = self.slot(&usage.entity)?;
            let pieces = &faces.pieces[curve];
            if usage.fragment.is_some() {
                self.cuts(curve)?;
            }
            let used = match usage.fragment {
                None => pieces.as_slice(),
                Some(Fragment { index, count, .. }) => usize::try_from(index)
                    .ok()
                    .filter(|_| usize::try_from(count) == Ok(pieces.len()))
                    .and_then(|index| pieces.get(index..=index))
                    .ok_or("a boundary use names a piece its entity does not have")?,
            };
            for edge in used {
                let edge = edge.ok_or(NO_REGION)?;
                if !found.remove(&edge) {
                    found.insert(edge);
                }
            }
        }
        Ok(found)
    }
}

#[cfg(test)]
mod tests;
