// SPDX-License-Identifier: Apache-2.0
//! An edge that a blend replaced, and the section across it.

#[cfg(test)]
mod tests;

use std::f64::consts::{PI, TAU};

use super::profile::{Place, Profile, Sample};
use super::{middle, Unproven};
use crate::geometry::analytic::CircleCurve;
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};

/// A bounded edge: a straight line, or an arc of a circle.
#[derive(Debug, Clone, Copy)]
pub struct BlendEdge {
    start: Point3,
    end: Point3,
    /// The circle of an arc. Two arcs of one circle join two points, and the
    /// rails of a blend tell which of them the edge is.
    circle: Option<Circle>,
}

/// A circle by its centre, its unit axis, and its radius.
#[derive(Debug, Clone, Copy)]
pub(super) struct Circle {
    pub(super) center: Point3,
    pub(super) axis: Vector3,
    pub(super) radius: f64,
}

impl BlendEdge {
    /// The straight edge from `start` to `end`, where it has a length.
    #[must_use]
    pub fn line(start: Point3, end: Point3) -> Option<Self> {
        let length = start.distance(end);
        (length.is_finite() && length > 0.0).then_some(Self {
            start,
            end,
            circle: None,
        })
    }

    /// The edge on `circle` from `start` to `end`. Two lengths within
    /// `resolution` of each other are equal.
    ///
    /// # Errors
    ///
    /// Returns [`Unproven::ClosedEdge`] where the two ends are one point, and
    /// [`Unproven::EdgeUnread`] where an end is not on the circle.
    pub fn arc(
        circle: &CircleCurve,
        start: Point3,
        end: Point3,
        resolution: f64,
    ) -> Result<Self, Unproven> {
        let circle = Circle {
            center: circle.center().get(),
            axis: *circle.frame().axis().as_raw(),
            radius: circle.radius().get(),
        };
        Self::on_circle(circle, start, end, resolution)
    }

    pub(super) fn on_circle(
        circle: Circle,
        start: Point3,
        end: Point3,
        resolution: f64,
    ) -> Result<Self, Unproven> {
        if start.distance(end) <= resolution {
            return Err(Unproven::ClosedEdge);
        }
        let on_circle = |point: Point3| {
            let arm = point.vector_from(circle.center);
            let height = arm.dot(circle.axis);
            let around = (arm - circle.axis.scale(height)).norm();
            height.abs() <= resolution && (around - circle.radius).abs() <= resolution
        };
        if !on_circle(start) || !on_circle(end) {
            return Err(Unproven::EdgeUnread);
        }
        Ok(Self {
            start,
            end,
            circle: Some(circle),
        })
    }

    /// The edge from its end to its start.
    pub(super) fn reversed(self) -> Self {
        Self {
            start: self.end,
            end: self.start,
            circle: self.circle,
        }
    }

    pub(super) fn start(self) -> Point3 {
        self.start
    }

    pub(super) fn end(self) -> Point3 {
        self.end
    }

    /// The section across the edge, where `rails` are the points of the rails
    /// beside it. An arc runs on the side that the rails cover: the rails of a
    /// chain also cover the other edges of the chain, so one point of a rail
    /// does not tell the side.
    pub(super) fn section_beside(self, rails: &[&[Point3]]) -> Result<Section, Unproven> {
        let ahead = self.section(None).ok_or(Unproven::EdgeUnread)?;
        let Some(circle) = self.circle else {
            return Ok(ahead);
        };
        let sweep = TAU - ahead.length / circle.radius;
        let axis = circle.axis.scale(-1.0);
        let back = Section::turned(Circle { axis, ..circle }, self.start, sweep)
            .ok_or(Unproven::EdgeUnread)?;
        match [ahead, back].map(|arc| arc.covered(rails)) {
            [true, true] => Err(Unproven::BothArcs),
            [true, false] => Ok(ahead),
            [false, true] => Ok(back),
            [false, false] => {
                let through = rails.iter().find_map(|rail| middle(rail));
                self.section(through).ok_or(Unproven::EdgeUnread)
            }
        }
    }

    /// The section across the edge. An arc runs on the side of `through`, and
    /// counterclockwise about the axis of its circle where that is `None`.
    pub(super) fn section(self, through: Option<Point3>) -> Option<Section> {
        let Some(circle) = self.circle else {
            let along = self.end.vector_from(self.start).unit()?;
            return Section::straight(self.start, along, self.start.distance(self.end));
        };
        let section = Section::turned(circle, self.start, 0.0)?;
        let sweep = section.angle(self.end).rem_euclid(TAU);
        let beyond = through.is_some_and(|point| section.angle(point).rem_euclid(TAU) > sweep);
        if beyond {
            let axis = circle.axis.scale(-1.0);
            Section::turned(Circle { axis, ..circle }, self.start, TAU - sweep)
        } else {
            Section::turned(circle, self.start, sweep)
        }
    }
}

/// The section across an edge, the same at each point of the edge: the plane
/// across a straight edge, or the half plane from the axis of an arc.
#[derive(Debug, Clone, Copy)]
pub(super) struct Section {
    /// A point of the straight edge, or the centre of the arc.
    origin: Point3,
    /// The unit direction of a straight edge, or the axis that an arc turns
    /// about counterclockwise.
    along: Vector3,
    /// Two unit directions across `along`. For an arc, the first runs from the
    /// centre to the start.
    axes: [Vector3; 2],
    /// The length of the edge.
    length: f64,
    turn: Option<Turn>,
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    /// The radius of the arc.
    radius: f64,
    /// The angle from the start of the arc to its middle.
    middle: f64,
}

impl Section {
    /// The section across the straight edge of `length` from `origin` in the
    /// unit direction `along`.
    pub(super) fn straight(origin: Point3, along: Vector3, length: f64) -> Option<Self> {
        let aside = if along.x.abs() < along.y.abs() {
            Vector3::new(1.0, 0.0, 0.0)
        } else {
            Vector3::new(0.0, 1.0, 0.0)
        };
        let first = along.cross(aside).unit()?;
        Some(Self {
            origin,
            along,
            axes: [first, along.cross(first)],
            length,
            turn: None,
        })
    }

    /// The section across the arc of `circle` that turns from `start` through
    /// `sweep`.
    pub(super) fn turned(circle: Circle, start: Point3, sweep: f64) -> Option<Self> {
        let arm = start.vector_from(circle.center);
        let first = (arm - circle.axis.scale(arm.dot(circle.axis))).unit()?;
        Some(Self {
            origin: circle.center,
            along: circle.axis,
            axes: [first, circle.axis.cross(first)],
            length: circle.radius * sweep,
            turn: Some(Turn {
                radius: circle.radius,
                middle: sweep / 2.0,
            }),
        })
    }

    pub(super) fn length(&self) -> f64 {
        self.length
    }

    /// The place of the edge.
    pub(super) fn edge(&self) -> Place {
        [self.turn.map_or(0.0, |turn| turn.radius), 0.0]
    }

    fn across(&self, point: Point3) -> Place {
        let arm = point.vector_from(self.origin);
        [arm.dot(self.axes[0]), arm.dot(self.axes[1])]
    }

    /// The angle of `point` about the axis, from the start of the arc.
    pub(super) fn angle(&self, point: Point3) -> f64 {
        let [x, y] = self.across(point);
        y.portable_atan2(x)
    }

    /// Whether `rails` pass the half planes from the axis through the quarter
    /// points and the middle of the arc. A rail that only ends at one of them
    /// covers no arc.
    fn covered(&self, rails: &[&[Point3]]) -> bool {
        let Some(turn) = self.turn else {
            return false;
        };
        let passed = |at: f64| {
            let off = |point: Point3| {
                let angle = self.angle(point) - at;
                angle - TAU * (angle / TAU).round()
            };
            rails.iter().flat_map(|rail| rail.windows(2)).any(|pair| {
                let (one, other) = (off(pair[0]), off(pair[1]));
                one * other <= 0.0 && (one - other).abs() < PI
            })
        };
        [0.5, 1.0, 1.5]
            .into_iter()
            .all(|part| passed(part * turn.middle))
    }

    /// Where `point` lies along the edge and in the section. The position
    /// along an arc is the length of the arc to it, measured on the edge.
    pub(super) fn sample(&self, point: Point3) -> Sample {
        let height = point.vector_from(self.origin).dot(self.along);
        let across = self.across(point);
        let Some(turn) = self.turn else {
            return Sample {
                station: height,
                point: across,
            };
        };
        // The far side of the circle from the middle of the arc parts the
        // points before the start from the points after the end.
        let angle = across[1].portable_atan2(across[0]);
        let angle = if angle < turn.middle - PI {
            angle + TAU
        } else {
            angle
        };
        Sample {
            station: turn.radius * angle,
            point: [across[0].portable_hypot(across[1]), height],
        }
    }

    /// The point of the straight edge at `place` that lies `station` along it,
    /// or the point at `place` that is turned by `station`.
    pub(super) fn point(&self, place: Place, station: f64) -> Point3 {
        let [first, second] = self.axes;
        if self.turn.is_some() {
            let (sine, cosine) = station.portable_sin_cos();
            let around = first.scale(cosine) + second.scale(sine);
            self.origin
                .translated(around, place[0])
                .translated(self.along, place[1])
        } else {
            self.origin
                .translated(first, place[0])
                .translated(second, place[1])
                .translated(self.along, station)
        }
    }

    /// The unit directions at an angle of zero and of a quarter turn.
    pub(super) fn axes(&self) -> [Vector3; 2] {
        self.axes
    }

    /// The profile of `surface`, where the section of the surface is the same
    /// along the whole edge to `resolution`. A cone has two halves, and the
    /// profile is of the half at the height of `near`.
    pub(super) fn profile(
        &self,
        surface: &SolvedSurfaceGeometry,
        near: Place,
        resolution: f64,
    ) -> Option<Profile> {
        match self.turn {
            None => self.swept_profile(surface, resolution),
            Some(turn) => self.turned_profile(surface, turn.radius, near, resolution),
        }
    }

    /// The profile of `surface`, where the whole edge lies on the surface.
    pub(super) fn profile_through_edge(
        &self,
        surface: &SolvedSurfaceGeometry,
        resolution: f64,
    ) -> Option<Profile> {
        let edge = self.edge();
        let profile = self.profile(surface, edge, resolution)?;
        let on_edge = match (self.turn, surface) {
            // The ends of a straight edge lie on the surface each by itself.
            (None, SolvedSurfaceGeometry::Plane(plane)) => {
                let normal = *plane.frame().axis().as_raw();
                let origin = plane.origin().get();
                [0.0, self.length].into_iter().all(|station| {
                    let point = self.point(edge, station);
                    point.vector_from(origin).dot(normal).abs() <= resolution
                })
            }
            _ => profile.distance(edge).abs() <= resolution,
        };
        on_edge.then_some(profile)
    }

    /// The profile of a plane along a straight edge, or of a cylinder whose
    /// axis runs along it.
    fn swept_profile(&self, surface: &SolvedSurfaceGeometry, resolution: f64) -> Option<Profile> {
        match surface {
            SolvedSurfaceGeometry::Plane(plane) => {
                let normal = *plane.frame().axis().as_raw();
                let rise = normal.dot(self.along) * self.length;
                if rise.abs() > 2.0 * resolution {
                    return None;
                }
                let flat = self.axes.map(|axis| normal.dot(axis));
                let size = flat[0].portable_hypot(flat[1]);
                let offset = self.origin.vector_from(plane.origin().get()).dot(normal);
                (size > 0.0).then(|| Profile::Line {
                    normal: flat.map(|part| part / size),
                    offset: offset / size,
                })
            }
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                let axis = *cylinder.frame().axis().as_raw();
                if axis.cross(self.along).norm() * self.length > resolution {
                    return None;
                }
                let origin = cylinder.origin().get();
                let foot = self.origin.vector_from(origin).dot(axis);
                Some(Profile::Circle {
                    center: self.across(origin.translated(axis, foot)),
                    radius: cylinder.radius().get(),
                })
            }
            _ => None,
        }
    }

    /// The profile of a surface of revolution about the axis of an arc of
    /// `reach`.
    fn turned_profile(
        &self,
        surface: &SolvedSurfaceGeometry,
        reach: f64,
        near: Place,
        resolution: f64,
    ) -> Option<Profile> {
        let height = |point: Point3| point.vector_from(self.origin).dot(self.along);
        let on_axis = |point: Point3| {
            let arm = point.vector_from(self.origin);
            (arm - self.along.scale(arm.dot(self.along))).norm() <= resolution
        };
        let along_axis = |axis: Vector3| axis.cross(self.along).norm() * reach <= resolution;
        // The point of the axis of a surface that is level with the arc.
        let level = |origin: Point3, axis: Vector3| {
            origin.translated(axis, self.origin.vector_from(origin).dot(axis))
        };
        match surface {
            SolvedSurfaceGeometry::Plane(plane) => {
                let normal = *plane.frame().axis().as_raw();
                along_axis(normal).then(|| Profile::Line {
                    normal: [0.0, normal.dot(self.along).signum()],
                    offset: self.origin.vector_from(plane.origin().get()).dot(normal),
                })
            }
            SolvedSurfaceGeometry::Cylinder(cylinder) => {
                let axis = *cylinder.frame().axis().as_raw();
                let coaxial = along_axis(axis) && on_axis(level(cylinder.origin().get(), axis));
                coaxial.then(|| Profile::Line {
                    normal: [1.0, 0.0],
                    offset: -cylinder.radius().get(),
                })
            }
            SolvedSurfaceGeometry::Cone(cone) => {
                let axis = *cone.frame().axis().as_raw();
                let origin = cone.origin().get();
                let radius = cone.radius().get();
                let round = (cone.ratio().get() - 1.0).abs() * reach <= resolution;
                if !round || !along_axis(axis) || !on_axis(level(origin, axis)) {
                    return None;
                }
                // The cone lies at the distance `|a + b h|` from the axis at
                // the height `h`.
                let rate = cone.half_angle().get().portable_tan() * axis.dot(self.along).signum();
                let at_zero = radius - rate * height(origin);
                let half = (at_zero + rate * near[1]).signum();
                let size = 1.0_f64.portable_hypot(rate);
                Some(Profile::Line {
                    normal: [1.0 / size, -half * rate / size],
                    offset: -half * at_zero / size,
                })
            }
            SolvedSurfaceGeometry::Sphere(sphere) => {
                let center = sphere.center().get();
                on_axis(center).then(|| Profile::Circle {
                    center: [0.0, height(center)],
                    radius: sphere.radius().get().abs(),
                })
            }
            SolvedSurfaceGeometry::Torus(torus) => {
                let axis = *torus.frame().axis().as_raw();
                let center = torus.center().get();
                (along_axis(axis) && on_axis(center)).then(|| Profile::Circle {
                    center: [torus.major_radius().get(), height(center)],
                    radius: torus.minor_radius().get().abs(),
                })
            }
            _ => None,
        }
    }
}
