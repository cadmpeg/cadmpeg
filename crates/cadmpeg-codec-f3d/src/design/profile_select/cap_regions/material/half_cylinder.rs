// SPDX-License-Identifier: Apache-2.0
//! The heights of a cylinder whose axis does not run along the Sketch normal.
//!
//! The line through a Sketch point along the normal meets such a cylinder at
//! two heights, so its face is read as an upper and a lower half. A line along
//! the axis runs on the cylinder. It meets the face where it has crossed the
//! boundary of the face an odd number of times. All vectors here are in the
//! frame of the Sketch: two components in the plane, then the height.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::TAU;

use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::numeric::planar::segment::{point_chord_distance, PlanarSegment};
use cadmpeg_ir::scalar::UnitVector3;

use super::{middle_of, parallel_vectors, part_within, Aabb2, Meets, Span, PERPENDICULAR_WALL};

/// One boundary edge of a face on the cylinder, measured from its origin.
#[derive(Clone)]
enum Rim {
    /// A part of a line along the axis, at one angle.
    Along(f64),
    /// A part of the section of the cylinder with a plane. At an angle with
    /// the radius vector `r` it lies at `offset - r * tilt` along the axis.
    Section {
        offset: f64,
        tilt: Vector3,
        turn: Option<Turn>,
    },
    /// An edge on a side wall, by the chords along its projection.
    OnWall(WallEdge),
    /// An edge that is known to lie in a box alone.
    Within([Vector3; 2]),
}

/// An edge on a half of the cylinder whose projection is known.
#[derive(Clone)]
struct WallEdge {
    chords: Vec<[Point2; 2]>,
    /// The projected ends of an open edge.
    ends: Option<[Point2; 2]>,
    is_upper: bool,
}

/// The angles of an open edge: from `from` over the positive angle `sweep`.
#[derive(Clone, Copy)]
struct Turn {
    from: f64,
    sweep: f64,
}

/// An edge as the history states it.
pub(super) struct Edge {
    pub(super) ends: [Vector3; 2],
    pub(super) interior: Option<Vector3>,
    /// The origin and direction of its line, or the center and normal of its
    /// circle or ellipse.
    pub(super) axis: Option<[Vector3; 2]>,
    pub(super) bounds: Option<[Vector3; 2]>,
    /// The chords along its projection, when it lies on a side wall.
    pub(super) chords: Option<Vec<PlanarSegment>>,
}

#[derive(Clone)]
pub(super) struct Cylinder {
    origin: Vector3,
    axis: Vector3,
    /// Two unit vectors across the axis.
    across: [Vector3; 2],
    radius: f64,
}

/// The upper or the lower half of a face on a cylinder.
pub(super) struct HalfCylinder {
    cylinder: Cylinder,
    rims: Vec<Rim>,
    pub(super) bounds: Aabb2,
    is_upper: bool,
}

fn between(from: f64, to: f64) -> f64 {
    f64::rem_euclid(to - from, TAU)
}

fn vec_add(left: Vector3, right: Vector3) -> Vector3 {
    Vector3::new(left.x + right.x, left.y + right.y, left.z + right.z)
}

fn vec_sub(left: Vector3, right: Vector3) -> Vector3 {
    Vector3::new(left.x - right.x, left.y - right.y, left.z - right.z)
}

impl WallEdge {
    /// Count the crossings of the edge with the line through `at` along the
    /// axis, before and after the point. `None` when the point lies on the edge.
    fn cross(
        &self,
        cylinder: &Cylinder,
        at: Vector3,
        tolerance: f64,
        crossings: &mut [Option<bool>; 2],
    ) -> Option<()> {
        let Vector3 { x, y, .. } = cylinder.axis;
        let length = x.hypot(y);
        // How far a point lies ahead on the line, and beside it.
        let from_point = |point: Point2| {
            let [u, v] = [point.u - at.x, point.v - at.y];
            [(u * x + v * y) / length, (v * x - u * y) / length]
        };
        for end in self.ends.iter().flatten() {
            let [ahead, beside] = from_point(*end);
            if beside.abs() <= tolerance {
                crossings[usize::from(ahead > 0.0)] = None;
            }
        }
        let point = Point2::new(at.x, at.y);
        for &[start, end] in &self.chords {
            if point_chord_distance(point, (start, end)) <= tolerance {
                return None;
            }
            let [from, to] = [start, end].map(from_point);
            if (from[1] >= 0.0) == (to[1] >= 0.0) {
                continue;
            }
            let share = from[1] / (from[1] - to[1]);
            let ahead = from[0] + share * (to[0] - from[0]);
            let side = &mut crossings[usize::from(ahead > 0.0)];
            *side = side.map(|odd| !odd);
        }
        Some(())
    }
}

impl Cylinder {
    pub(super) fn new(origin: Vector3, axis: Vector3, radius: f64) -> Option<Self> {
        let axis = UnitVector3::normalized(axis)?;
        Some(Self {
            origin,
            axis: Vector3::from(axis),
            across: axis.derived_basis().map(Vector3::from),
            radius,
        })
    }

    fn angle(&self, at: Vector3) -> f64 {
        at.dot(self.across[1]).atan2(at.dot(self.across[0]))
    }

    fn radial(&self, at: Vector3) -> Vector3 {
        vec_sub(at, self.axis.scale(at.dot(self.axis)))
    }

    /// `None` when nothing bounds where the edge lies.
    fn rim(&self, edge: &Edge, tolerance: f64) -> Option<Rim> {
        self.known_rim(edge, tolerance)
            .or_else(|| self.wall_edge(edge, tolerance).map(Rim::OnWall))
            .or_else(|| {
                let margin = Vector3::new(tolerance, tolerance, tolerance);
                let [low, high] = edge.bounds?.map(|corner| vec_sub(corner, self.origin));
                Some(Rim::Within([vec_sub(low, margin), vec_add(high, margin)]))
            })
    }

    /// An edge on a side wall whose box lies on one side of the plane through
    /// the axis that divides the halves.
    fn wall_edge(&self, edge: &Edge, tolerance: f64) -> Option<WallEdge> {
        let place = |point: Point2| Point2::new(point.u - self.origin.x, point.v - self.origin.y);
        let chords = edge
            .chords
            .as_ref()?
            .iter()
            .map(|chord| {
                let (start, end) = chord.ends();
                [start, end].map(place)
            })
            .collect::<Vec<_>>();
        let [low, high] = edge.bounds?;
        let middles = [
            [low.x, low.y],
            [low.x, high.y],
            [high.x, low.y],
            [high.x, high.y],
        ]
        .map(|[u, v]| self.middle_height(Point2::new(u, v)));
        let is_upper = middles.iter().all(|middle| low.z > middle + tolerance);
        if !is_upper && !middles.iter().all(|middle| high.z < middle - tolerance) {
            return None;
        }
        let [start, end] = edge.ends.map(|end| place(Point2::new(end.x, end.y)));
        let is_open = (start.u - end.u).hypot(start.v - end.v) > tolerance;
        Some(WallEdge {
            chords,
            ends: is_open.then_some([start, end]),
            is_upper,
        })
    }

    /// The height nearest to the axis on the line through a point along the
    /// normal.
    fn middle_height(&self, point: Point2) -> f64 {
        let from = self.radial(vec_sub(Vector3::new(point.u, point.v, 0.0), self.origin));
        let step = self.radial(Vector3::new(0.0, 0.0, 1.0));
        -from.dot(step) / step.dot(step)
    }

    fn known_rim(&self, edge: &Edge, tolerance: f64) -> Option<Rim> {
        let [start, end] = edge.ends.map(|point| vec_sub(point, self.origin));
        let middle = vec_sub(edge.interior?, self.origin);
        let is_on = |point: &Vector3| (self.radial(*point).norm() - self.radius).abs() <= tolerance;
        if ![start, end, middle].iter().all(is_on) {
            return None;
        }
        let is_closed = vec_sub(end, start).norm() <= tolerance;
        let beside = |point: Vector3| self.radial(vec_sub(point, start)).norm() > tolerance;
        let [at, normal] = edge.axis?;
        let normal = normal.unit()?;
        let at = vec_sub(at, self.origin);
        let along = normal.dot(self.axis);
        if !beside(end) && !beside(middle) {
            // A helix can hold its three points on one line too.
            let is_line = parallel_vectors(normal, self.axis);
            return (is_line && !is_closed).then(|| Rim::Along(self.angle(start)));
        }
        if along.abs() <= PERPENDICULAR_WALL
            || [start, end, middle]
                .iter()
                .any(|point| vec_sub(*point, at).dot(normal).abs() > tolerance)
        {
            return None;
        }
        let tilt = normal.scale(along.recip());
        let turn = if is_closed {
            None
        } else {
            let [first, last, inner] = [start, end, middle].map(|point| self.angle(point));
            let sweep = between(first, last);
            Some(if between(first, inner) < sweep {
                Turn { from: first, sweep }
            } else {
                Turn {
                    from: last,
                    sweep: TAU - sweep,
                }
            })
        };
        Some(Rim::Section {
            offset: at.dot(tilt),
            tilt,
            turn,
        })
    }

    /// The part of the line through `at` along the axis that lies in a box,
    /// measured from `at`.
    fn part_within(&self, at: Vector3, [low, high]: [Vector3; 2]) -> Option<[f64; 2]> {
        let [mut from, mut to] = [f64::NEG_INFINITY, f64::INFINITY];
        for (at, step, low, high) in [
            (at.x, self.axis.x, low.x, high.x),
            (at.y, self.axis.y, low.y, high.y),
            (at.z, self.axis.z, low.z, high.z),
        ] {
            if step.abs() <= PERPENDICULAR_WALL {
                (low..=high).contains(&at).then_some(())?;
                continue;
            }
            let [a, b] = [(low - at) / step, (high - at) / step];
            from = from.max(a.min(b));
            to = to.min(a.max(b));
        }
        (from <= to).then_some([from, to])
    }
}

impl HalfCylinder {
    /// The two halves of the face within `edges`. `None` when the face has no
    /// edge, or an edge that can lie anywhere.
    pub(super) fn both(
        cylinder: &Cylinder,
        edges: &[Edge],
        bounds: Aabb2,
        tolerance: f64,
    ) -> Option<[Self; 2]> {
        let rims = edges
            .iter()
            .map(|edge| cylinder.rim(edge, tolerance))
            .collect::<Option<Vec<_>>>()?;
        (!rims.is_empty()).then(|| {
            [false, true].map(|is_upper| Self {
                cylinder: cylinder.clone(),
                rims: rims.clone(),
                bounds,
                is_upper,
            })
        })
    }

    /// The middle of the line through a point within the cylinder, and its
    /// distance from the axis.
    fn column(&self, point: Point2) -> (f64, f64) {
        let cylinder = &self.cylinder;
        let from = cylinder.radial(vec_sub(
            Vector3::new(point.u, point.v, 0.0),
            cylinder.origin,
        ));
        let step = cylinder.radial(Vector3::new(0.0, 0.0, 1.0));
        let middle = cylinder.middle_height(point);
        (middle, vec_add(from, step.scale(middle)).norm())
    }

    /// Half the length within the cylinder of a line along the normal at
    /// `nearest` from the axis.
    fn reach(&self, nearest: f64) -> f64 {
        let cylinder = &self.cylinder;
        let chord = cylinder.radius.powi(2) - nearest.powi(2);
        chord.max(0.0).sqrt() / cylinder.radial(Vector3::new(0.0, 0.0, 1.0)).norm()
    }

    /// The height of this half of the cylinder over a point. Beside the line
    /// where the two halves meet, the heights of both. `None` where the
    /// cylinder is not over the point.
    fn heights(&self, point: Point2, tolerance: f64) -> Option<Span> {
        let radius = self.cylinder.radius;
        let (middle, nearest) = self.column(point);
        if nearest > radius + tolerance {
            None
        } else if nearest > radius - tolerance {
            let reach = self.reach((nearest - 2.0 * tolerance).max(0.0));
            Some([middle - reach, middle + reach])
        } else if self.is_upper {
            Some([middle + self.reach(nearest); 2])
        } else {
            Some([middle - self.reach(nearest); 2])
        }
    }

    /// The heights between which the whole cylinder lies over a point.
    pub(super) fn span(&self, point: Point2, tolerance: f64) -> Option<Span> {
        let (middle, nearest) = self.column(point);
        let reach = self.reach((nearest - 2.0 * tolerance).max(0.0));
        (nearest <= self.cylinder.radius + tolerance).then_some([middle - reach, middle + reach])
    }

    /// Points of `area` at which the face can lie: its middle, and the middles
    /// of three lines along the cylinder, one under its axis and one `inset`
    /// inside each of its two sides.
    pub(super) fn probes(&self, area: Aabb2, inset: f64) -> Vec<Point2> {
        let Cylinder {
            origin,
            axis,
            radius,
            ..
        } = &self.cylinder;
        let center = middle_of(area);
        let mut points = vec![center];
        let length = axis.x.hypot(axis.y);
        if length <= PERPENDICULAR_WALL {
            return points;
        }
        let [u, v] = [axis.x / length, axis.y / length];
        let ahead = (center.u - origin.x) * u + (center.v - origin.y) * v;
        let reach = (area.max_u - area.min_u).hypot(area.max_v - area.min_v);
        for side in [0.0, inset - radius, radius - inset] {
            let at = |along: f64| {
                Point2::new(
                    origin.x + along * u - side * v,
                    origin.y + along * v + side * u,
                )
            };
            let line = PlanarSegment::Line {
                start: at(ahead - reach),
                end: at(ahead + reach),
            };
            points.extend(part_within(&line, area).map(|part| part.middle()));
        }
        points
    }

    pub(super) fn meets(&self, point: Point2, tolerance: f64) -> Meets {
        if !self.bounds.contains(point) {
            return Meets::Beside;
        }
        let Some([low, high]) = self.heights(point, tolerance) else {
            return Meets::Beside;
        };
        if low < high {
            return Meets::Unread([low, high]);
        }
        let at = vec_sub(Vector3::new(point.u, point.v, low), self.cylinder.origin);
        match self.holds(at, tolerance) {
            Some(true) => Meets::At(low),
            Some(false) => Meets::Beside,
            None => Meets::Unread([low, high]),
        }
    }

    /// Whether the face holds a point of the cylinder. `None` on its boundary,
    /// and when an edge hides both ways along the axis.
    fn holds(&self, at: Vector3, tolerance: f64) -> Option<bool> {
        let cylinder = &self.cylinder;
        let along = at.dot(cylinder.axis);
        let radial = cylinder.radial(at);
        let angle = cylinder.angle(at);
        let is_near = |angle: f64| cylinder.radius * angle.min(TAU - angle).abs() <= tolerance;
        // Whether the line crosses the boundary an odd number of times before
        // and after the point.
        let mut crossings = [Some(false); 2];
        for rim in &self.rims {
            match rim {
                Rim::Along(other) => {
                    if is_near(between(*other, angle)) {
                        return None;
                    }
                }
                Rim::Section { offset, tilt, turn } => {
                    let ahead = offset - radial.dot(*tilt) - along;
                    let turned = turn.map(|turn| (between(turn.from, angle), turn.sweep));
                    let is_at_end = turned.is_some_and(|(turned, sweep)| {
                        is_near(turned) || is_near((turned - sweep).abs())
                    });
                    let is_crossed = turned.is_none_or(|(turned, sweep)| turned < sweep);
                    if !is_at_end && !is_crossed {
                        continue;
                    }
                    if ahead.abs() <= tolerance * tilt.norm() {
                        return None;
                    }
                    let side = &mut crossings[usize::from(ahead > 0.0)];
                    *side = side.filter(|_| !is_at_end).map(|odd| !odd);
                }
                Rim::OnWall(edge) => {
                    if edge.is_upper == self.is_upper {
                        edge.cross(cylinder, at, tolerance, &mut crossings)?;
                    }
                }
                Rim::Within(bounds) => {
                    let Some([from, to]) = cylinder.part_within(at, *bounds) else {
                        continue;
                    };
                    if from <= 0.0 && to >= 0.0 {
                        return None;
                    }
                    crossings[usize::from(from > 0.0)] = None;
                }
            }
        }
        match crossings {
            [Some(before), Some(after)] => (before == after).then_some(before),
            [before, after] => before.or(after),
        }
    }
}

#[cfg(test)]
mod tests;
