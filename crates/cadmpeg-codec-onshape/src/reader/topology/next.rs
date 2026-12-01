// SPDX-License-Identifier: Apache-2.0
//! Exact `UP_TO_NEXT` target proof: the first stored planar input face that every
//! ray of a closed convex line profile meets. Face footprints are line boundaries;
//! no sample, area or bounding box decides coverage.
use serde_json::Value;

use super::super::selection::{Picked, Profile as Selected};
use super::super::sketch::{self, SolvedEntity, SolvedGeometry, SolvedSketch};
use super::super::{features, rows, text, Mapping};
use super::{cross, sub, unit, vector, State};

const ROUNDOFF_FACTOR: f64 = 128.0;
const WORK_LIMIT: usize = 1_000_000;

type Point = [f64; 2];
type Segment = (Point, Point);

/// Takes `cost` units from the one work budget of a proof.
fn charge(work: &mut usize, cost: Option<usize>) -> Mapping<()> {
    let cost = cost.ok_or("the exact extent work count exceeds the limit")?;
    *work = work
        .checked_sub(cost)
        .ok_or("the exact extent work budget is exhausted")?;
    Ok(())
}

/// Work of the quadratic profile checks: chain ordering and convexity.
fn profile_cost(corners: usize) -> Option<usize> {
    corners.checked_mul(corners)?.checked_mul(2)
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(a, b)| a * b).sum()
}

fn along([x, y, z]: [f64; 3], amount: f64, [dx, dy, dz]: [f64; 3]) -> [f64; 3] {
    [x + amount * dx, y + amount * dy, z + amount * dz]
}

fn roundoff(points: &[[f64; 3]]) -> f64 {
    ROUNDOFF_FACTOR * f64::EPSILON * points.iter().flatten().map(|v| v.abs()).fold(1.0, f64::max)
}

fn dot2(a: Point, b: Point) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross2(a: Point, b: Point) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn sub2(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn gap(a: Point, b: Point) -> f64 {
    let [x, y] = sub2(a, b);
    x.hypot(y)
}

fn distance_to(point: Point, (a, b): Segment) -> f64 {
    let edge = sub2(b, a);
    let length = dot2(edge, edge);
    let t = if length > 0.0 {
        (dot2(sub2(point, a), edge) / length).clamp(0.0, 1.0)
    } else {
        0.0
    };
    gap(point, [a[0] + t * edge[0], a[1] + t * edge[1]])
}

/// True when the segments intersect or lie within `tolerance` of each other.
fn touches(first: Segment, second: Segment, tolerance: f64) -> bool {
    let (a, b) = first;
    let (c, d) = second;
    let side = |p: Point, q: Point, r: Point| cross2(sub2(q, p), sub2(r, p));
    if side(a, b, c) * side(a, b, d) < 0.0 && side(c, d, a) * side(c, d, b) < 0.0 {
        return true;
    }
    [c, d]
        .into_iter()
        .any(|p| distance_to(p, first) <= tolerance)
        || [a, b]
            .into_iter()
            .any(|p| distance_to(p, second) <= tolerance)
}

/// Lower and upper bound of each coordinate: `[min x, max x, min y, max y]`.
fn bounds<'a>(points: impl IntoIterator<Item = &'a Point>) -> [f64; 4] {
    points.into_iter().fold(
        [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ],
        |[x0, x1, y0, y1], p| [x0.min(p[0]), x1.max(p[0]), y0.min(p[1]), y1.max(p[1])],
    )
}

fn scale(segments: &[Segment]) -> f64 {
    ROUNDOFF_FACTOR
        * f64::EPSILON
        * segments
            .iter()
            .flat_map(|(a, b)| [a, b])
            .flatten()
            .map(|v| v.abs())
            .fold(1.0, f64::max)
}

/// Orders segments into one closed chain: each member's start meets the previous end.
/// Returns each member's index and whether it runs against its stored direction.
fn chain(segments: &[Segment]) -> Mapping<Vec<(usize, bool)>> {
    let tolerance = scale(segments);
    let mut remaining: Vec<usize> = (0..segments.len()).collect();
    let first = remaining.pop().ok_or("a stored boundary has no curves")?;
    let (start, mut end) = segments
        .get(first)
        .copied()
        .ok_or("a stored boundary curve is missing")?;
    let mut members = vec![(first, false)];
    while gap(start, end) > tolerance {
        let mut matches = Vec::new();
        for (position, &index) in remaining.iter().enumerate() {
            let (a, b) = segments
                .get(index)
                .copied()
                .ok_or("a stored boundary curve is missing")?;
            if gap(end, a) <= tolerance {
                matches.push((position, false));
            }
            if gap(end, b) <= tolerance {
                matches.push((position, true));
            }
        }
        let [(position, reversed)] = matches.as_slice() else {
            return Err("the stored boundary is open or contradictory".into());
        };
        let index = remaining.remove(*position);
        let (a, b) = segments
            .get(index)
            .copied()
            .ok_or("a stored boundary curve is missing")?;
        end = if *reversed { a } else { b };
        members.push((index, *reversed));
    }
    if !remaining.is_empty() {
        return Err("a stored boundary has disconnected curves".into());
    }
    Ok(members)
}

/// A closed polygon in chain order.
#[derive(Debug)]
struct Ring(Vec<Point>);

impl Ring {
    fn new(segments: &[Segment], order: &[(usize, bool)]) -> Mapping<Self> {
        order
            .iter()
            .map(|&(index, reversed)| {
                segments
                    .get(index)
                    .map(|&(a, b)| if reversed { b } else { a })
                    .ok_or_else(|| "a stored boundary curve is missing".to_owned())
            })
            .collect::<Mapping<Vec<_>>>()
            .map(Self)
    }

    fn edges(&self) -> impl Iterator<Item = Segment> + '_ {
        self.0
            .iter()
            .copied()
            .zip(self.0.iter().copied().cycle().skip(1))
    }

    fn tolerance(&self) -> f64 {
        ROUNDOFF_FACTOR
            * f64::EPSILON
            * self.0.iter().flatten().map(|v| v.abs()).fold(1.0, f64::max)
    }

    /// Even-odd containment; callers apply it only to points off every boundary.
    fn contains(&self, [x, y]: Point) -> bool {
        self.edges()
            .filter(|&([_, ay], [_, by])| (ay > y) != (by > y))
            .filter(|&([ax, ay], [bx, by])| x < ax + (y - ay) / (by - ay) * (bx - ax))
            .count()
            % 2
            == 1
    }

    fn first(&self) -> Mapping<Point> {
        self.0
            .first()
            .copied()
            .ok_or_else(|| "a stored boundary is empty".into())
    }

    fn touches(&self, other: &Self) -> bool {
        let tolerance = self.tolerance().max(other.tolerance());
        self.edges()
            .any(|a| other.edges().any(|b| touches(a, b, tolerance)))
    }

    /// A simple polygon: at least three nondegenerate edges, none meeting another
    /// except at a shared vertex.
    fn admit(&self) -> Mapping<()> {
        let tolerance = self.tolerance();
        let edges: Vec<Segment> = self.edges().collect();
        if edges.len() < 3 {
            return Err("a stored boundary needs at least three edges".into());
        }
        for (i, &first) in edges.iter().enumerate() {
            if gap(first.0, first.1) <= tolerance {
                return Err("a stored boundary has a degenerate edge".into());
            }
            for (j, &second) in edges.iter().enumerate().skip(i + 1) {
                let bad = if j == i + 1 {
                    distance_to(first.0, second) <= tolerance
                        || distance_to(second.1, first) <= tolerance
                } else if i == 0 && j + 1 == edges.len() {
                    distance_to(first.1, second) <= tolerance
                        || distance_to(second.0, first) <= tolerance
                } else {
                    touches(first, second, tolerance)
                };
                if bad {
                    return Err("a stored boundary overlaps or crosses itself".into());
                }
            }
        }
        Ok(())
    }
}

/// A face's outer boundary and holes, each admitted as a simple polygon.
#[derive(Debug)]
struct Outline {
    outer: Ring,
    holes: Vec<Ring>,
}

impl Outline {
    fn new(loops: Vec<(bool, Ring)>) -> Mapping<Self> {
        let mut outer = None;
        let mut holes = Vec::new();
        for (is_outer, ring) in loops {
            ring.admit()?;
            if is_outer {
                if outer.replace(ring).is_some() {
                    return Err("the stored target repeats its outer boundary".into());
                }
            } else {
                holes.push(ring);
            }
        }
        let outer = outer.ok_or("the stored target has no outer boundary")?;
        for (i, hole) in holes.iter().enumerate() {
            if outer.touches(hole) || !outer.contains(hole.first()?) {
                return Err("a stored target hole lies outside its outer boundary".into());
            }
            for other in holes.iter().take(i) {
                if hole.touches(other)
                    || hole.contains(other.first()?)
                    || other.contains(hole.first()?)
                {
                    return Err("the stored target hole boundaries touch or nest".into());
                }
            }
        }
        Ok(Self { outer, holes })
    }

    /// Closed-region overlap with a profile. A touch counts as overlap.
    fn overlaps(&self, profile: &Ring) -> Mapping<bool> {
        if std::iter::once(&self.outer)
            .chain(&self.holes)
            .any(|ring| ring.touches(profile))
            || profile.contains(self.outer.first()?)
        {
            return Ok(true);
        }
        let point = profile.first()?;
        Ok(self.outer.contains(point) && !self.holes.iter().any(|hole| hole.contains(point)))
    }

    /// Whether a profile lies on the face's material, given the least and greatest value of
    /// `point . normal - offset` over the profile. `None` when the outer boundary is not convex.
    fn convex_cover(
        &self,
        tolerance: f64,
        extent: impl Fn(Point, f64) -> [f64; 2],
    ) -> Option<bool> {
        let mut covered = true;
        for (start, end) in self.outer.edges() {
            let normal = [start[1] - end[1], end[0] - start[0]];
            let offset = dot2(start, normal);
            let (low, high) = self
                .outer
                .0
                .iter()
                .map(|point| dot2(*point, normal) - offset)
                .fold((0.0_f64, 0.0_f64), |(l, h), v| (l.min(v), h.max(v)));
            let limit = tolerance * normal[0].hypot(normal[1]);
            let [least, most] = extent(normal, offset);
            if low >= -limit && high > limit {
                covered &= least >= -limit;
            } else if high <= limit && low < -limit {
                covered &= most <= limit;
            } else {
                return None;
            }
        }
        Some(covered)
    }

    /// Whether the closed convex profile lies on the face's material.
    fn covers(&self, profile: &Ring) -> Mapping<bool> {
        let tolerance = self.outer.tolerance().max(profile.tolerance());
        let extent = |normal: Point, offset: f64| ring_extent(profile, normal, offset);
        match self.convex_cover(tolerance, extent) {
            Some(false) => return Ok(false),
            Some(true) => {}
            None => {
                if self.outer.touches(profile) || !self.outer.contains(profile.first()?) {
                    return Ok(false);
                }
            }
        }
        for hole in &self.holes {
            if hole.touches(profile)
                || profile.contains(hole.first()?)
                || hole.contains(profile.first()?)
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Closed-region overlap with a disk. A touch counts as overlap.
    fn overlaps_disk(&self, center: Point, radius: f64) -> bool {
        let tolerance = self.outer.tolerance().max(disk_tolerance(center, radius));
        let reaches = |ring: &Ring| {
            ring.edges()
                .any(|edge| distance_to(center, edge) <= radius + tolerance)
        };
        reaches(&self.outer)
            || self.holes.iter().any(reaches)
            || self.outer.contains(center) && !self.holes.iter().any(|hole| hole.contains(center))
    }

    /// Whether the closed disk lies on the face's material.
    fn covers_disk(&self, center: Point, radius: f64) -> bool {
        let tolerance = self.outer.tolerance().max(disk_tolerance(center, radius));
        let extent = |normal: Point, offset: f64| {
            let side = dot2(center, normal) - offset;
            let spread = radius * normal[0].hypot(normal[1]);
            [side - spread, side + spread]
        };
        let clear = |ring: &Ring| {
            ring.edges()
                .all(|edge| distance_to(center, edge) > radius + tolerance)
        };
        match self.convex_cover(tolerance, extent) {
            Some(false) => return false,
            Some(true) => {}
            None => {
                if !clear(&self.outer) || !self.outer.contains(center) {
                    return false;
                }
            }
        }
        self.holes
            .iter()
            .all(|hole| clear(hole) && !hole.contains(center))
    }
}

/// Least and greatest value of `point . normal - offset` over the corners of a ring.
fn ring_extent(ring: &Ring, normal: Point, offset: f64) -> [f64; 2] {
    ring.0
        .iter()
        .map(|point| dot2(*point, normal) - offset)
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| {
            [l.min(v), h.max(v)]
        })
}

fn disk_tolerance([x, y]: Point, radius: f64) -> f64 {
    ROUNDOFF_FACTOR * f64::EPSILON * [x.abs(), y.abs(), radius].into_iter().fold(1.0, f64::max)
}

/// The footprint of a profile in its sketch frame.
#[derive(Debug)]
enum Shape {
    /// A closed line boundary.
    Polygon(Ring),
    /// One full circle and the disk it bounds.
    Disk { center: Point, radius: f64 },
}

impl Shape {
    /// Lower and upper bound of each coordinate: `[min x, max x, min y, max y]`.
    fn bounds(&self) -> [f64; 4] {
        match self {
            Self::Polygon(ring) => bounds(&ring.0),
            Self::Disk {
                center: [x, y],
                radius,
            } => [x - radius, x + radius, y - radius, y + radius],
        }
    }

    /// Corner count, for the work budget.
    fn size(&self) -> usize {
        match self {
            Self::Polygon(ring) => ring.0.len(),
            Self::Disk { .. } => 4,
        }
    }

    fn overlaps(&self, outline: &Outline) -> Mapping<bool> {
        match self {
            Self::Polygon(ring) => outline.overlaps(ring),
            Self::Disk { center, radius } => Ok(outline.overlaps_disk(*center, *radius)),
        }
    }

    fn covered_by(&self, outline: &Outline) -> Mapping<bool> {
        match self {
            Self::Polygon(ring) => outline.covers(ring),
            Self::Disk { center, radius } => Ok(outline.covers_disk(*center, *radius)),
        }
    }
}

/// Signed travel to a plane as an affine function of a profile point.
#[derive(Clone, Copy)]
struct Affine {
    constant: f64,
    axis: Point,
}

impl Affine {
    /// The least and greatest value over the profile.
    fn range(self, profile: &Ring) -> [f64; 2] {
        profile
            .0
            .iter()
            .map(|&point| self.constant + dot2(self.axis, point))
            .fold([f64::INFINITY, f64::NEG_INFINITY], |[l, h], v| {
                [l.min(v), h.max(v)]
            })
    }

    /// The least and greatest value over a profile shape.
    fn range_over(self, shape: &Shape) -> [f64; 2] {
        match shape {
            Shape::Polygon(ring) => self.range(ring),
            Shape::Disk { center, radius } => {
                let middle = self.constant + dot2(self.axis, *center);
                let spread = radius * self.axis[0].hypot(self.axis[1]);
                [middle - spread, middle + spread]
            }
        }
    }

    fn minus(self, other: Self) -> Self {
        Self {
            constant: self.constant - other.constant,
            axis: sub2(self.axis, other.axis),
        }
    }
}

struct Face {
    id: String,
    /// Travel to the plane; absent when the plane is parallel to the travel.
    time: Option<Affine>,
    /// Signed offset of a parallel plane across the profile.
    parallel_side: [f64; 2],
    /// The face's footprint in the profile frame, for a plane met by the travel.
    outline: Option<Outline>,
    /// Footprint bounds `[min u, max u, min v, max v]`.
    bounds: [f64; 4],
}

/// The sketch frame of the profile: origin, axes and travel direction.
struct Frame {
    origin: [f64; 3],
    x: [f64; 3],
    y: [f64; 3],
    travel: [f64; 3],
}

impl Frame {
    fn project(&self, point: [f64; 3]) -> Point {
        let offset = sub(point, self.origin);
        [dot(offset, self.x), dot(offset, self.y)]
    }
}

struct Profile {
    frame: Frame,
    shape: Shape,
    /// The profile corners and their stored ends in world coordinates, in chain order.
    corners: Vec<[f64; 3]>,
    ends: Vec<[f64; 3]>,
    normal: [f64; 3],
}

/// One source curve of a profile and its used parameter interval; `None` is the whole range.
type SourceCurve<'a> = (&'a SolvedEntity, Option<[f64; 2]>);

/// The source curves of the profile with the interval of each: the whole parameter range for
/// a whole-sketch profile, the trimmed interval of each boundary use for one hole-free region.
fn source_curves<'a>(
    profile: &'a Selected,
    sketches: &'a [SolvedSketch],
) -> Mapping<(&'a SolvedSketch, Vec<SourceCurve<'a>>)> {
    let (id, region) = match profile {
        Selected::Sketch(id) => (id, None),
        Selected::Regions { sketch, regions } => match regions.as_slice() {
            [region] if region.holes.is_empty() => (sketch, Some(region)),
            _ => return Err("needs one closed source sketch boundary".into()),
        },
        Selected::Entities(_) => return Err("needs one closed source sketch boundary".into()),
    };
    let sketch = sketch::find(sketches, id.as_str()).ok_or("source sketch is missing")?;
    let curves = match region {
        None => sketch
            .entities
            .iter()
            .filter(|entity| !entity.construction)
            .map(|entity| (entity, None))
            .collect(),
        Some(region) => region
            .outer
            .iter()
            .map(|usage| {
                sketch
                    .entities
                    .iter()
                    .find(|entity| entity.id == usage.entity)
                    .map(|entity| (entity, Some(usage.interval)))
                    .ok_or_else(|| "a source region curve is missing".to_owned())
            })
            .collect::<Mapping<Vec<_>>>()?,
    };
    Ok((sketch, curves))
}

/// The point of a stored line at parameter `t`, where the stored ends are 0 and 1.
fn along_line((a, b): Segment, t: f64) -> Point {
    [a[0] * (1.0 - t) + b[0] * t, a[1] * (1.0 - t) + b[1] * t]
}

fn read_profile(
    feature: &Value,
    profile: &Selected,
    sketches: &[SolvedSketch],
    work: &mut usize,
) -> Mapping<Profile> {
    let (sketch, curves) = source_curves(profile, sketches)?;
    let frame = sketch.frame;
    let origin = frame.origin;
    let normal = unit(frame.normal)?;
    let x = unit(frame.u_axis)?;
    let y = cross(normal, x);
    let reversed = features::enabled(feature, "oppositeDirection")?;
    let travel = normal.map(|v| if reversed { -v } else { v });
    let frame = Frame {
        origin,
        x,
        y,
        travel,
    };
    if let [(entity, interval)] = curves.as_slice() {
        if let SolvedGeometry::Circle { center, radius } = &entity.geometry {
            if interval.is_some_and(|interval| {
                interval.map(f64::to_bits) != [0.0_f64.to_bits(), std::f64::consts::TAU.to_bits()]
            }) {
                return Err("needs a full source circle".into());
            }
            if !(radius.is_finite()
                && *radius > 0.0
                && center.u.is_finite()
                && center.v.is_finite())
            {
                return Err("needs a finite source circle".into());
            }
            return Ok(Profile {
                frame,
                shape: Shape::Disk {
                    center: [center.u, center.v],
                    radius: *radius,
                },
                corners: Vec::new(),
                ends: Vec::new(),
                normal,
            });
        }
    }
    let mut segments = Vec::new();
    for (entity, interval) in curves {
        if entity.geometry.kind() != "line" {
            return Err("needs stored straight source edges".into());
        }
        let local = |key| -> Mapping<Point> {
            let p = entity.geometry.at(key)?;
            Ok([p.u, p.v])
        };
        let stored = (local("start")?, local("end")?);
        segments.push(match interval {
            Some([from, to]) => (along_line(stored, from), along_line(stored, to)),
            None => stored,
        });
    }
    charge(work, profile_cost(segments.len()))?;
    let order = chain(&segments)?;
    let ring = Ring::new(&segments, &order)?;
    let lift = |[u, v]: Point| along(along(origin, u, x), v, y);
    let mut corners = Vec::new();
    let mut ends = Vec::new();
    for &(index, flipped) in &order {
        let (a, b) = segments
            .get(index)
            .copied()
            .ok_or("a source curve is missing")?;
        let (a, b) = if flipped { (b, a) } else { (a, b) };
        corners.push(lift(a));
        ends.push(lift(b));
    }
    Ok(Profile {
        frame,
        shape: Shape::Polygon(ring),
        corners,
        ends,
        normal,
    })
}

/// A closed boundary of stored endpoints that bends one way only.
fn convex(points: &[[f64; 3]], ends: &[[f64; 3]], normal: [f64; 3]) -> Mapping<()> {
    if points.len() < 3 {
        return Err("needs a bounded closed convex boundary".into());
    }
    let tolerance = roundoff(points);
    let mut sense = None;
    for (index, start) in points.iter().enumerate() {
        let next = points
            .get((index + 1) % points.len())
            .ok_or("boundary endpoint is missing")?;
        let end = ends.get(index).ok_or("boundary endpoint is missing")?;
        if sub(*next, *end).into_iter().any(|v| v.abs() > tolerance) {
            return Err("needs a closed boundary of stored endpoints".into());
        }
        let direction = unit(sub(*end, *start))?;
        for candidate in points {
            let side = dot(cross(direction, sub(*candidate, *start)), normal);
            if !side.is_finite() {
                return Err("boundary exceeds the finite range".into());
            }
            if side.abs() > tolerance {
                let positive = side > 0.0;
                if sense.is_some_and(|sense| sense != positive) {
                    return Err("needs a convex boundary of stored lines".into());
                }
                sense = Some(positive);
            }
        }
    }
    if sense.is_none() {
        return Err("needs a nondegenerate closed boundary".into());
    }
    Ok(())
}

/// One stored input face as a plane, its travel function and its line outline.
fn read_face(
    id: &str,
    face: &Value,
    state: &State,
    profile: &Profile,
    work: &mut usize,
) -> Mapping<Face> {
    let frame = &profile.frame;
    let surface = face
        .get("surface")
        .ok_or("a stored target surface is missing")?;
    if text(surface, "type")? != "PLANE" {
        return Err("a stored input surface has no supported analytic intersection yet".into());
    }
    let origin = vector(
        surface
            .get("origin")
            .ok_or("a stored target plane origin is missing")?,
        1000.0,
    )?;
    let normal = unit(vector(
        surface
            .get("normal")
            .ok_or("a stored target plane normal is missing")?,
        1.0,
    )?)?;
    let denominator = dot(normal, frame.travel);
    if denominator != 0.0 && denominator.abs() <= ROUNDOFF_FACTOR * f64::EPSILON {
        return Err("a stored input plane is nearly parallel to the travel direction; its intersection is unresolved".into());
    }
    let signed = Affine {
        constant: dot(normal, sub(origin, frame.origin)),
        axis: [-dot(normal, frame.x), -dot(normal, frame.y)],
    };
    let time = (denominator != 0.0).then(|| Affine {
        constant: signed.constant / denominator,
        axis: signed.axis.map(|a| a / denominator),
    });
    // An algebraic chart for the stored loops; never a sketch attachment frame.
    let reference = if normal[0].abs() < normal[1].abs() {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let face_x = unit(cross(normal, reference))?;
    let face_y = cross(normal, face_x);
    let chart = |point: [f64; 3]| {
        let offset = sub(point, origin);
        [dot(offset, face_x), dot(offset, face_y)]
    };
    let loops = rows(face, "loops")?;
    let count = loops.iter().try_fold(0usize, |total, lp| {
        total
            .checked_add(rows(lp, "coedges")?.len())
            .ok_or_else(|| "the exact extent boundary count exceeds the limit".to_owned())
    })?;
    let cost = count
        .checked_mul(count)
        .and_then(|cost| cost.checked_mul(3))
        .and_then(|cost| {
            count
                .checked_mul(profile.shape.size())
                .and_then(|n| n.checked_mul(4))
                .and_then(|n| cost.checked_add(n))
        })
        .ok_or("the exact extent work count exceeds the limit")?;
    *work = work
        .checked_sub(cost)
        .ok_or("the exact extent work budget is exhausted")?;
    let mut charted = Vec::new();
    let mut footprint = Vec::new();
    for lp in loops {
        let is_outer = lp
            .get("isOuter")
            .and_then(Value::as_bool)
            .ok_or("the stored target loop has no outer/hole role")?;
        let mut chart_segments = Vec::new();
        let mut footprint_segments = Vec::new();
        for coedge in rows(lp, "coedges")? {
            let edge = state
                .edges
                .get(text(coedge, "edgeId")?)
                .ok_or("a stored target boundary edge is missing")?;
            let carrier = edge
                .get("curve")
                .ok_or("a stored target boundary carrier is missing")?;
            if text(carrier, "type")? != "LINE" {
                return Err(
                    "a stored target boundary needs a supported exact curve intersection".into(),
                );
            }
            let geometry = edge
                .get("geometry")
                .ok_or("a stored target boundary interval is missing")?;
            let start = vector(
                geometry
                    .get("startPoint")
                    .ok_or("a stored target boundary start is missing")?,
                1000.0,
            )?;
            let end = vector(
                geometry
                    .get("endPoint")
                    .ok_or("a stored target boundary end is missing")?,
                1000.0,
            )?;
            let line_origin = vector(
                carrier
                    .get("origin")
                    .ok_or("a stored line origin is missing")?,
                1000.0,
            )?;
            let line_direction = unit(vector(
                carrier
                    .get("direction")
                    .ok_or("a stored line direction is missing")?,
                1.0,
            )?)?;
            let tolerance = roundoff(&[start, end, line_origin, origin]);
            for endpoint in [start, end] {
                if dot(normal, sub(endpoint, origin)).abs() > tolerance
                    || cross(sub(endpoint, line_origin), line_direction)
                        .into_iter()
                        .any(|residual| residual.abs() > tolerance)
                {
                    return Err(
                        "a stored target boundary contradicts its plane or line carrier".into(),
                    );
                }
            }
            chart_segments.push((chart(start), chart(end)));
            footprint_segments.push((frame.project(start), frame.project(end)));
        }
        *work = work
            .checked_sub(chart_segments.len())
            .ok_or("the exact extent work budget is exhausted")?;
        let order = chain(&chart_segments)?;
        charted.push((is_outer, Ring::new(&chart_segments, &order)?));
        footprint.push((is_outer, Ring::new(&footprint_segments, &order)?));
    }
    if charted.is_empty() {
        return Err("the stored target face has no closed boundaries".into());
    }
    let bounds = bounds(footprint.iter().flat_map(|(_, ring)| &ring.0));
    let outline = if time.is_some() {
        Some(Outline::new(footprint)?)
    } else {
        // The face chart admits the loops of a plane parallel to the travel direction.
        Outline::new(charted)?;
        None
    };
    Ok(Face {
        id: id.to_owned(),
        time,
        parallel_side: signed.range_over(&profile.shape),
        outline,
        bounds,
    })
}

pub(super) fn prove(
    state: &State,
    feature: &Value,
    profile: &Selected,
    sketches: &[SolvedSketch],
) -> Mapping<Picked> {
    let mut work = WORK_LIMIT;
    let profile = read_profile(feature, profile, sketches, &mut work)?;
    if matches!(profile.shape, Shape::Polygon(_)) {
        convex(&profile.corners, &profile.ends, profile.normal)?;
    }
    let reach = profile.shape.bounds();
    let tolerance =
        ROUNDOFF_FACTOR * f64::EPSILON * reach.iter().map(|v| v.abs()).fold(1.0_f64, f64::max);
    let mut faces = Vec::new();
    for (id, face) in &state.faces {
        if !state.live_faces.contains(id) {
            // The body is consumed by a composite and is not a live part.
            continue;
        }
        let face = read_face(id, face, state, &profile, &mut work)?;
        if face.bounds[1] < reach[0] - tolerance
            || face.bounds[0] > reach[1] + tolerance
            || face.bounds[3] < reach[2] - tolerance
            || face.bounds[2] > reach[3] + tolerance
        {
            continue;
        }
        if let Some(outline) = &face.outline {
            if !profile.shape.overlaps(outline)? {
                continue;
            }
        }
        faces.push(face);
    }
    charge(
        &mut work,
        faces
            .len()
            .checked_mul(faces.len())
            .and_then(|n| n.checked_mul(profile.shape.size()))
            .and_then(|n| n.checked_mul(2)),
    )?;
    for candidate in &faces {
        let (Some(time), Some(outline)) = (candidate.time, &candidate.outline) else {
            continue;
        };
        if time.range_over(&profile.shape)[0] <= tolerance || !profile.shape.covered_by(outline)? {
            continue;
        }
        let blocks = |other: &Face| match other.time {
            Some(other_time) => {
                other_time.range_over(&profile.shape)[1] > tolerance
                    && other_time.minus(time).range_over(&profile.shape)[0] < -tolerance
            }
            None => other.parallel_side[0] < -tolerance && other.parallel_side[1] > tolerance,
        };
        let mut first = true;
        for other in &faces {
            charge(&mut work, Some(1))?;
            if blocks(other) {
                first = false;
                break;
            }
        }
        if first {
            return Ok(Picked {
                state: state.input.id.clone(),
                native: "Onshape UP_TO_NEXT".to_owned(),
                ids: vec![candidate.id.clone()],
            });
        }
    }
    Err(
        "no stored input face proves closed-boundary coverage and the first positive intersection"
            .into(),
    )
}

#[cfg(test)]
mod tests;
