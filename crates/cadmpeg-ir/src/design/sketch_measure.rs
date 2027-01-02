// SPDX-License-Identifier: Apache-2.0
//! How far the solved geometry of a sketch is from what a relation states.
//!
//! The caller gives the [`Shape`] of each operand and, through [`Tolerance`],
//! how exact the solved coordinates are. A relation that incidence and
//! arithmetic on points, lines, circles, and ellipses do not decide has no
//! residual.
//!
//! A [`SketchRelation`] names operands and a [`StatedRelation`] places, some
//! relations of one with several of the other. Each has a table that gives the
//! shapes of a relation to its rule, and each rule stands once, on [`Shape`]
//! or [`Straight`].

use std::f64::consts::{PI, TAU};

use super::ops::sketch::{
    AngleOperands, CircleSide, DistanceAxis, Operand, PlanarCurve, RadialMeasure, SketchRelation,
    SketchSpace, SpatialCurve,
};
use super::selection::PrincipalEntity;
use super::stated_relation::{EntityClass, Place, StatedRelation};
use crate::geometry::InlineCurve;
use crate::math::{portable::Portable, Vector3};
use crate::scalar::FinitePoint2;
use crate::scalar::IncreasingParameterInterval;
use crate::units::Tolerances;

/// How exact the solved coordinates of a sketch are.
pub trait Tolerance {
    /// The largest difference of two lengths that are equal, where the greater
    /// is `size`.
    fn length(&self, size: f64) -> f64;

    /// The largest angle, in radians, between two directions that are equal.
    /// `spread` is the sum of 2 / length over the segments that give the
    /// directions: an error of the ends of a segment turns its direction by at
    /// most that many times the error.
    fn angle(&self, spread: f64) -> f64;

    /// [`Self::angle`] for the directions of two segments, of the spreads
    /// `first` and `second`.
    fn angle_between(&self, first: f64, second: f64) -> f64 {
        self.angle(first + second)
    }

    /// The angle, in radians, by which the line of a segment of `spread` may
    /// turn beyond its ends, where its ends are `within` of their places.
    fn swing(&self, within: f64, spread: f64) -> f64 {
        within * spread
    }
}

/// The largest angle, in radians, that the ends of a segment leave of its
/// direction.
const DIRECTION_ALLOWANCE_LIMIT: f64 = 1.0e-4;

/// The angle by which a segment of `spread` 2 / length turns when its ends are
/// `within` of their places, at most the limit. A segment no longer than
/// `within` has no direction, and an unbounded line has an exact one: 0.
#[must_use]
pub fn direction_allowance(within: f64, spread: f64) -> f64 {
    let turn = within * spread;
    if turn < 2.0 {
        turn.min(DIRECTION_ALLOWANCE_LIMIT)
    } else {
        0.0
    }
}

impl Tolerance for Tolerances {
    fn length(&self, _: f64) -> f64 {
        self.linear.get()
    }

    fn angle(&self, spread: f64) -> f64 {
        self.linear.get().mul_add(spread, self.angular.get())
    }
}

/// How far solved geometry is from what a relation states.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Residual {
    off: f64,
    holds: bool,
}

impl Residual {
    /// The distance or the angle, in radians, by which the geometry misses the
    /// relation. Where the relation makes two demands, that of the one it
    /// misses.
    #[must_use]
    pub const fn off(self) -> f64 {
        self.off
    }

    /// Whether the geometry has the relation within its tolerance.
    #[must_use]
    pub const fn holds(self) -> bool {
        self.holds
    }

    fn new(off: f64, within: f64) -> Self {
        Self {
            off,
            holds: off <= within,
        }
    }

    fn lengths(first: f64, second: f64, tolerance: &impl Tolerance) -> Self {
        let size = first.abs().max(second.abs());
        Self::new((first - second).abs(), tolerance.length(size))
    }

    fn positions(first: Vector3, second: Vector3, tolerance: &impl Tolerance) -> Self {
        let size = Shape::Point(first)
            .reach()
            .max(Shape::Point(second).reach());
        Self::new((first - second).norm(), tolerance.length(size))
    }

    fn and(self, other: Self) -> Self {
        match (self.holds, other.holds) {
            (false, true) => self,
            (true, false) => other,
            _ if self.off >= other.off => self,
            _ => other,
        }
    }

    fn or(self, other: Self) -> Self {
        if self.off <= other.off {
            self
        } else {
            other
        }
    }
}

/// A line, bounded from `through` along `direction` where it has a length.
#[derive(Debug, Clone, Copy, PartialEq, cadmpeg_derive::New)]
pub struct Straight {
    /// A point of the line, the start of a segment.
    pub through: Vector3,
    /// The unit direction.
    pub direction: Vector3,
    /// The length of a segment.
    pub length: Option<f64>,
}

impl Straight {
    /// The segment from `start` to `end`, `None` where the two are one point.
    #[must_use]
    pub fn segment(start: Vector3, end: Vector3) -> Option<Self> {
        let along = end - start;
        let length = along.norm();
        (length > 0.0 && length.is_finite()).then(|| Self {
            through: start,
            direction: Vector3::new(along.x / length, along.y / length, along.z / length),
            length: Some(length),
        })
    }

    /// 2 / length of a segment. An unbounded line gives its direction exactly.
    #[must_use]
    pub fn spread(self) -> f64 {
        self.length.map_or(0.0, |length| 2.0 / length)
    }

    /// The sine of the angle between the two lines.
    #[must_use]
    pub fn sine(self, other: Self) -> f64 {
        self.direction.cross(other.direction).norm().min(1.0)
    }

    /// The angle between the two directions, from 0 to pi.
    #[must_use]
    pub fn angle(self, other: Self) -> f64 {
        self.direction
            .cross(other.direction)
            .norm()
            .portable_atan2(self.direction.dot(other.direction))
    }

    /// The distance from `point` to the unbounded line.
    #[must_use]
    pub fn distance(self, point: Vector3) -> f64 {
        (point - self.through).cross(self.direction).norm()
    }

    /// The position of `point` along the line, from `through`.
    #[must_use]
    pub fn along(self, point: Vector3) -> f64 {
        (point - self.through).dot(self.direction)
    }

    fn beyond(self, point: Vector3) -> f64 {
        let along = self.along(point);
        self.length
            .map_or(0.0, |length| (along - length).max(-along).max(0.0))
    }

    fn swung(self, within: f64, away: f64, tolerance: &impl Tolerance) -> f64 {
        within + tolerance.swing(within, self.spread()) * away
    }

    fn on(self, point: Vector3, tolerance: &impl Tolerance) -> Residual {
        let within = tolerance.length(Shape::Point(point).reach());
        let beyond = self.beyond(point);
        if self.length.is_some_and(|length| length <= within) {
            return Residual::new(self.distance(point).portable_hypot(beyond), within);
        }
        Residual::new(self.distance(point), self.swung(within, beyond, tolerance))
    }

    fn touches(
        self,
        center: Vector3,
        support: f64,
        turn: f64,
        tolerance: &impl Tolerance,
    ) -> Residual {
        let distance = self.distance(center);
        let within = tolerance.length(distance.max(support));
        Residual::new(
            (distance - support).abs(),
            self.swung(within, self.beyond(center) + turn, tolerance),
        )
    }

    fn mirrors(self, first: Vector3, second: Vector3, tolerance: &impl Tolerance) -> Residual {
        let middle = (first + second).scale(0.5);
        let joining = second - first;
        let off = (2.0 * self.distance(middle)).portable_hypot(joining.dot(self.direction));
        let size = Shape::Point(first)
            .reach()
            .max(Shape::Point(second).reach());
        let away = 2.0 * self.beyond(middle) + joining.norm();
        Residual::new(off, self.swung(tolerance.length(size), away, tolerance))
    }

    /// The end of a segment.
    #[must_use]
    pub fn end(self) -> Option<Vector3> {
        Some(self.through + self.direction.scale(self.length?))
    }

    /// Whether the spans of two segments along this one meet, or are at most
    /// `gap` apart. An unbounded line spans all.
    #[must_use]
    pub fn spans_meet(self, other: Self, gap: f64) -> bool {
        let (Some(length), Some(end)) = (self.length, other.end()) else {
            return true;
        };
        let (first, second) = (self.along(other.through), self.along(end));
        first.min(second).max(0.0) <= first.max(second).min(length) + gap
    }

    /// Each end of each of the two segments, with the other line. An unbounded
    /// line has an end only where both lines are unbounded: its point.
    fn ends_across(self, other: Self) -> impl Iterator<Item = (Vector3, Self)> {
        let unbounded = self.length.is_none() && other.length.is_none();
        [(self, other), (other, self)]
            .into_iter()
            .filter(move |(ends, _)| unbounded || ends.length.is_some())
            .flat_map(|(ends, line)| {
                std::iter::once(ends.through)
                    .chain(ends.end())
                    .map(move |end| (end, line))
            })
    }

    /// The least and the greatest distance between two parallel lines, `None`
    /// where they are not parallel. The line of a segment is known beyond its
    /// ends only within what `tolerance` leaves of its direction.
    #[must_use]
    pub fn apart(self, other: Self, tolerance: &impl Tolerance) -> Option<[f64; 2]> {
        if !self.parallel(other, tolerance).holds {
            return None;
        }
        let mut range = [f64::INFINITY, f64::NEG_INFINITY];
        for (end, line) in self.ends_across(other) {
            let distance = line.distance(end);
            let within = tolerance.length(distance);
            let slack = tolerance.swing(within, line.spread()) * line.beyond(end);
            range = [
                range[0].min(distance - slack),
                range[1].max(distance + slack),
            ];
        }
        Some(range)
    }

    /// Whether the lines are parallel `distance` apart: the sine of the angle
    /// between them is at most `sine`, and each end of each segment is
    /// `distance` from the other line, `within` a length.
    #[must_use]
    pub fn parallel_at(self, other: Self, distance: f64, sine: f64, within: f64) -> bool {
        self.sine(other) <= sine
            && self
                .ends_across(other)
                .all(|(end, line)| (line.distance(end) - distance).abs() <= within)
    }

    fn parallel(self, other: Self, tolerance: &impl Tolerance) -> Residual {
        let allowance = tolerance.angle_between(self.spread(), other.spread());
        Residual::new(self.sine(other).portable_asin(), allowance)
    }

    fn perpendicular(self, other: Self, tolerance: &impl Tolerance) -> Residual {
        let cosine = self.direction.dot(other.direction).abs().min(1.0);
        let allowance = tolerance.angle_between(self.spread(), other.spread());
        Residual::new(cosine.portable_asin(), allowance)
    }

    fn level(self, across: fn(Vector3) -> f64, tolerance: &impl Tolerance) -> Residual {
        let off = across(self.direction).abs().min(1.0).portable_asin();
        Residual::new(off, tolerance.angle(self.spread()))
    }

    /// The angle `stated` between the lines. Neither line has a stated
    /// direction, and the angle can be stated for each sector.
    #[must_use]
    pub fn at_angle(self, other: Self, stated: f64, tolerance: &impl Tolerance) -> Residual {
        let between = self.angle(other);
        let off = [between, PI - between, PI + between, TAU - between]
            .into_iter()
            .map(|sector| {
                let difference = (stated - sector).rem_euclid(TAU);
                difference.min(TAU - difference)
            })
            .fold(f64::INFINITY, f64::min);
        Residual::new(off, tolerance.angle_between(self.spread(), other.spread()))
    }
}

/// The solved geometry of an operand. A circle or an ellipse lies in the plane
/// of its sketch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A point.
    Point(Vector3),
    /// A line.
    Line(Straight),
    /// A circle, or an arc on its circle.
    Circle {
        /// The center.
        center: Vector3,
        /// The radius.
        radius: f64,
        /// The point at the middle of an arc.
        middle: Option<Vector3>,
        /// The start and end points of an arc.
        ends: Option<[Vector3; 2]>,
    },
    /// An ellipse, or an arc on its ellipse.
    Ellipse {
        /// The center.
        center: Vector3,
        /// The unit direction of the major axis.
        major: Vector3,
        /// The major and the minor radius.
        radii: [f64; 2],
    },
}

fn plane([u, v]: [f64; 2]) -> Vector3 {
    Vector3::new(u, v, 0.0)
}

impl Shape {
    /// The point at `position` in the plane of a sketch.
    #[must_use]
    pub fn point(position: [f64; 2]) -> Self {
        Self::Point(plane(position))
    }

    /// The segment between two points in the plane of a sketch, `None` where
    /// they are one point.
    #[must_use]
    pub fn segment(start: [f64; 2], end: [f64; 2]) -> Option<Self> {
        Straight::segment(plane(start), plane(end)).map(Self::Line)
    }

    /// The circle about `center` in the plane of a sketch, or the arc on it
    /// that runs counterclockwise from the first angle to the second.
    #[must_use]
    pub fn circle(center: [f64; 2], radius: f64, arc: Option<[f64; 2]>) -> Self {
        let center = plane(center);
        let at = |angle: f64| {
            let (sin, cos) = angle.portable_sin_cos();
            center + plane([radius * cos, radius * sin])
        };
        let (middle, ends) = match arc {
            Some([start, end]) => {
                let end = if end < start { end + TAU } else { end };
                (Some(at(start.midpoint(end))), Some([at(start), at(end)]))
            }
            None => (None, None),
        };
        Self::Circle {
            center,
            radius,
            middle,
            ends,
        }
    }

    /// The ellipse about `center` in the plane of a sketch.
    #[must_use]
    pub fn ellipse(center: [f64; 2], major: [f64; 2], radii: [f64; 2]) -> Self {
        Self::Ellipse {
            center: plane(center),
            major: plane(major),
            radii,
        }
    }

    /// The shape of a solved planar curve that is no spline, parabola or
    /// hyperbola.
    #[must_use]
    pub fn of_planar(curve: &PlanarCurve) -> Option<Self> {
        let at = |point: &FinitePoint2| {
            let point = point.get();
            [point.u, point.v]
        };
        match curve {
            PlanarCurve::Point(point) => Some(Self::point(at(point))),
            PlanarCurve::Line { start, end } => Self::segment(at(start), at(end)),
            PlanarCurve::InfiniteLine { through, direction } => Some(Self::Line(Straight::new(
                plane(at(through)),
                plane(direction.get()),
            ))),
            PlanarCurve::Circle { center, radius } => {
                Some(Self::circle(at(center), radius.get(), None))
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let arc = Some([start.get(), end.get()]);
                Some(Self::circle(at(center), radius.get(), arc))
            }
            PlanarCurve::Ellipse {
                center,
                major,
                radii: [major_radius, minor_radius],
                ..
            } => {
                let radii = [major_radius.get(), minor_radius.get()];
                Some(Self::ellipse(at(center), major.get(), radii))
            }
            _ => None,
        }
    }

    /// The shape of a solved spatial point or line.
    #[must_use]
    pub fn of_spatial(curve: &SpatialCurve) -> Option<Self> {
        match curve {
            SpatialCurve::Point(point) => {
                let point = point.get();
                Some(Self::Point(Vector3::new(point.x, point.y, point.z)))
            }
            SpatialCurve::Bounded(curve) => {
                let InlineCurve::Line(line) = &curve.carrier else {
                    return None;
                };
                let origin = line.origin().get();
                let direction = Vector3::from(line.direction());
                let start = curve.range.map_or(0.0, IncreasingParameterInterval::lower);
                Some(Self::Line(Straight {
                    length: curve.range.map(|range| range.upper() - range.lower()),
                    ..Straight::new(
                        Vector3::new(origin.x, origin.y, origin.z) + direction.scale(start),
                        direction,
                    )
                }))
            }
        }
    }

    /// The origin or an axis of a sketch, in its plane.
    #[must_use]
    pub fn of_frame(entity: PrincipalEntity) -> Option<Self> {
        let axis = |direction| Self::Line(Straight::new(plane([0.0; 2]), plane(direction)));
        match entity {
            PrincipalEntity::Origin => Some(Self::point([0.0; 2])),
            PrincipalEntity::XAxis => Some(axis([1.0, 0.0])),
            PrincipalEntity::YAxis => Some(axis([0.0, 1.0])),
            _ => None,
        }
    }

    /// The largest coordinate or radius that gives the shape.
    #[must_use]
    pub fn reach(self) -> f64 {
        let of = |point: Vector3| point.x.abs().max(point.y.abs()).max(point.z.abs());
        match self {
            Self::Point(point) => of(point),
            Self::Line(line) => line.end().map_or(0.0, of).max(of(line.through)),
            Self::Circle { center, radius, .. } => of(center).max(radius),
            Self::Ellipse { center, radii, .. } => of(center).max(radii[0]),
        }
    }

    /// The distance between two points or between a point and an unbounded
    /// line.
    #[must_use]
    pub fn distance(self, other: Self) -> Option<f64> {
        match (self, other) {
            (Self::Point(first), Self::Point(second)) => Some((first - second).norm()),
            (Self::Point(point), Self::Line(line)) | (Self::Line(line), Self::Point(point)) => {
                Some(line.distance(point))
            }
            _ => None,
        }
    }

    fn line(self) -> Option<Straight> {
        match self {
            Self::Line(line) => Some(line),
            _ => None,
        }
    }

    fn center(self) -> Option<Vector3> {
        match self {
            Self::Circle { center, .. } | Self::Ellipse { center, .. } => Some(center),
            _ => None,
        }
    }

    fn sizes(self) -> Option<(EntityClass, [f64; 2])> {
        match self {
            Self::Line(line) => Some((EntityClass::Line, [line.length?; 2])),
            Self::Circle { radius, .. } => Some((EntityClass::Circle, [radius; 2])),
            Self::Ellipse { radii, .. } => Some((EntityClass::Ellipse, radii)),
            Self::Point(_) => None,
        }
    }

    /// A point that is another point or that lies on a line or a circle.
    #[must_use]
    pub fn meets(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        match (self, other) {
            (Self::Point(first), Self::Point(second)) => {
                Some(Residual::positions(first, second, tolerance))
            }
            (Self::Point(point), Self::Line(line)) | (Self::Line(line), Self::Point(point)) => {
                Some(line.on(point, tolerance))
            }
            (Self::Point(point), Self::Circle { center, radius, .. })
            | (Self::Circle { center, radius, .. }, Self::Point(point)) => {
                let distance = (point - center).norm();
                Some(Residual::lengths(distance, radius, tolerance))
            }
            _ => None,
        }
    }

    fn concentric(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        let (first, second) = (self.center()?, other.center()?);
        Some(Residual::positions(first, second, tolerance))
    }

    fn collinear(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        let (first, second) = (self.line()?, other.line()?);
        let size = |line: Straight| line.length.unwrap_or(f64::INFINITY);
        let (long, short) = if size(first) >= size(second) {
            (first, second)
        } else {
            (second, first)
        };
        let on = long.on(short.through, tolerance);
        Some(long.parallel(short, tolerance).and(on))
    }

    /// A line and a circle or an ellipse, or two circles, that touch.
    #[must_use]
    pub fn tangent(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        match (self, other) {
            (Self::Line(line), Self::Circle { center, radius, .. })
            | (Self::Circle { center, radius, .. }, Self::Line(line)) => {
                Some(line.touches(center, radius, 0.0, tolerance))
            }
            (
                Self::Line(line),
                Self::Ellipse {
                    center,
                    major,
                    radii,
                },
            )
            | (
                Self::Ellipse {
                    center,
                    major,
                    radii,
                },
                Self::Line(line),
            ) => {
                let across = line.direction.cross(major).norm();
                let along = line.direction.dot(major);
                let support = (radii[0] * across).portable_hypot(radii[1] * along);
                Some(line.touches(center, support, (radii[0] - radii[1]).abs(), tolerance))
            }
            (
                Self::Circle {
                    center: first,
                    radius: first_radius,
                    ..
                },
                Self::Circle {
                    center: second,
                    radius: second_radius,
                    ..
                },
            ) => {
                let distance = (first - second).norm();
                let outside = Residual::lengths(distance, first_radius + second_radius, tolerance);
                let inside = (first_radius - second_radius).abs();
                Some(outside.or(Residual::lengths(distance, inside, tolerance)))
            }
            _ => None,
        }
    }

    fn beside(
        self,
        other: Self,
        across: fn(Vector3) -> f64,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let (Self::Point(first), Self::Point(second)) = (self, other) else {
            return None;
        };
        Some(Residual::lengths(across(first), across(second), tolerance))
    }

    /// How far two points are from one height. Other shapes have no answer.
    #[must_use]
    pub fn one_height(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        self.beside(other, height, tolerance)
    }

    /// How far two points are from one lying above the other.
    #[must_use]
    pub fn one_width(self, other: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        self.beside(other, width, tolerance)
    }

    fn halves(self, of: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        let middle = match of {
            Self::Line(line) => line.through + line.direction.scale(line.length? * 0.5),
            Self::Circle { middle, .. } => middle?,
            _ => return None,
        };
        let Self::Point(point) = self else {
            return None;
        };
        Some(Residual::positions(point, middle, tolerance))
    }

    /// How far `other` is from the image of `self` in `about`, a line or a
    /// point. `None` where the two kinds do not decide it.
    #[must_use]
    pub fn mirrors(self, other: Self, about: Self, tolerance: &impl Tolerance) -> Option<Residual> {
        let across = |first: Vector3, second| match about {
            Self::Line(line) => Some(line.mirrors(first, second, tolerance)),
            Self::Point(center) => {
                let image = center.scale(2.0) - first;
                Some(Residual::positions(image, second, tolerance))
            }
            _ => None,
        };
        let pair_mirrors = |a: [Vector3; 2], b: [Vector3; 2]| -> Option<Residual> {
            let direct = across(a[0], b[0])?.and(across(a[1], b[1])?);
            let swapped = across(a[0], b[1])?.and(across(a[1], b[0])?);
            Some(direct.or(swapped))
        };
        match (self, other) {
            (Self::Point(first), Self::Point(second)) => across(first, second),
            (Self::Line(first), Self::Line(second)) => match (first.end(), second.end()) {
                (Some(first_end), Some(second_end)) => {
                    pair_mirrors([first.through, first_end], [second.through, second_end])
                }
                (None, None) => {
                    let (reflected_point, reflected_dir) = match about {
                        Self::Line(axis) => {
                            let along = axis.direction;
                            let offset = first.through - axis.through;
                            let foot = axis.through + along.scale(offset.dot(along));
                            let point = foot.scale(2.0) - first.through;
                            let dir =
                                along.scale(2.0 * first.direction.dot(along)) - first.direction;
                            (point, dir)
                        }
                        Self::Point(center) => (center.scale(2.0) - first.through, first.direction),
                        _ => return None,
                    };
                    let reflected = Straight::new(reflected_point, reflected_dir);
                    Some(
                        second
                            .parallel(reflected, tolerance)
                            .and(second.on(reflected.through, tolerance)),
                    )
                }
                _ => None,
            },
            (
                Self::Circle {
                    center: first,
                    radius: first_radius,
                    middle: first_middle,
                    ends: first_ends,
                },
                Self::Circle {
                    center: second,
                    radius: second_radius,
                    middle: second_middle,
                    ends: second_ends,
                },
            ) => {
                let sizes = Residual::lengths(first_radius, second_radius, tolerance);
                let base = across(first, second)?.and(sizes);
                match (first_middle, first_ends, second_middle, second_ends) {
                    (None, None, None, None) => Some(base),
                    (Some(fm), Some(fe), Some(sm), Some(se)) => {
                        Some(base.and(across(fm, sm)?).and(pair_mirrors(fe, se)?))
                    }
                    _ => None,
                }
            }
            (
                Self::Ellipse {
                    center: first,
                    major: first_major,
                    radii: first_radii,
                },
                Self::Ellipse {
                    center: second,
                    major: second_major,
                    radii: second_radii,
                },
            ) => {
                let size = |axis: usize| {
                    Residual::lengths(first_radii[axis], second_radii[axis], tolerance)
                };
                let vertex = first + first_major.scale(first_radii[0]);
                let reach = second_major.scale(second_radii[0]);
                let [near, far] = [second + reach, second - reach].map(|end| across(vertex, end));
                let vertex = near.filter(|near| near.holds()).or(far)?;
                let center = across(first, second)?;
                Some(center.and(vertex).and(size(0)).and(size(1)))
            }
            _ => None,
        }
    }

    fn equal(
        shapes: impl IntoIterator<Item = Option<Self>>,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let mut range: Option<(EntityClass, [[f64; 2]; 2])> = None;
        for shape in shapes {
            let (class, sizes) = shape?.sizes()?;
            let (first, ranges) = range.get_or_insert((class, sizes.map(|size| [size; 2])));
            if *first != class {
                return None;
            }
            for ([low, high], size) in ranges.iter_mut().zip(sizes) {
                *low = low.min(size);
                *high = high.max(size);
            }
        }
        let (_, [first, second]) = range?;
        let equal = |[low, high]: [f64; 2]| Residual::lengths(low, high, tolerance);
        Some(equal(first).and(equal(second)))
    }

    fn equally_apart(
        first: [Self; 2],
        second: [Self; 2],
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let distance = |pair: [Self; 2]| match pair {
            [Self::Point(first), Self::Point(second)] => Some((first - second).norm()),
            _ => None,
        };
        Some(Residual::lengths(
            distance(first)?,
            distance(second)?,
            tolerance,
        ))
    }

    /// The distance of two shapes from the sides of their circles. Where two
    /// centers coincide, both places lie on one ray from the center.
    fn between_sides(
        self,
        other: Self,
        [first, second]: [CircleSide; 2],
        across: Option<fn(Vector3) -> f64>,
        tolerance: &impl Tolerance,
    ) -> Option<f64> {
        let round = |shape| match shape {
            Self::Point(point) => Some((point, 0.0)),
            Self::Circle { center, radius, .. } => Some((center, radius)),
            _ => None,
        };
        let (apart, reaches) = match (self, other) {
            (Self::Line(line), round_one) | (round_one, Self::Line(line)) if across.is_none() => {
                let (center, radius) = round(round_one)?;
                let line_first = matches!(self, Self::Line(_));
                let side = if line_first { second } else { first };
                (line.distance(center), [side.reach(radius), 0.0])
            }
            _ => {
                let ((a, first_radius), (b, second_radius)) = (round(self)?, round(other)?);
                let apart = across.map_or((a - b).norm(), |across| (across(a) - across(b)).abs());
                let reaches = [first.reach(first_radius), second.reach(second_radius)];
                if Residual::lengths(apart, 0.0, tolerance).holds() {
                    return Some((reaches[0].abs() - reaches[1].abs()).abs());
                }
                (apart, reaches)
            }
        };
        Some((apart + reaches[0] + reaches[1]).abs())
    }

    fn at_distance<S: SketchSpace>(
        self,
        other: Self,
        along: Option<&DistanceAxis<S>>,
        (doubled, sides): (bool, Option<[CircleSide; 2]>),
        stated: f64,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let across: Option<fn(Vector3) -> f64> = match along {
            None | Some(DistanceAxis::Aligned) => None,
            Some(DistanceAxis::Horizontal) => Some(width),
            Some(DistanceAxis::Vertical) => Some(height),
            Some(DistanceAxis::Along(_)) => return None,
        };
        let sided = sides.map(|sides| self.between_sides(other, sides, across, tolerance));
        let [low, high] = match (self, other, across) {
            _ if sided.is_some() => [sided??; 2],
            (Self::Line(first), Self::Line(second), None) => first.apart(second, tolerance)?,
            (first, second, None) => [first.distance(second)?; 2],
            (Self::Point(first), Self::Point(second), Some(across)) => {
                [(across(first) - across(second)).abs(); 2]
            }
            _ => return None,
        }
        .map(|end| if doubled { 2.0 * end } else { end });
        let stated = stated.abs();
        Some(Residual::lengths(
            stated.max(low).min(high),
            stated,
            tolerance,
        ))
    }

    fn round(
        self,
        measure: RadialMeasure,
        stated: f64,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let measured = match (self, measure) {
            (Self::Circle { radius, .. }, RadialMeasure::Radius) => radius,
            (Self::Circle { radius, .. }, RadialMeasure::Diameter) => 2.0 * radius,
            (Self::Ellipse { radii, .. }, RadialMeasure::MajorRadius) => radii[0],
            (Self::Ellipse { radii, .. }, RadialMeasure::MinorRadius) => radii[1],
            _ => return None,
        };
        Some(Residual::lengths(measured, stated, tolerance))
    }
}

fn height(point: Vector3) -> f64 {
    point.y
}

fn width(point: Vector3) -> f64 {
    point.x
}

impl<S: SketchSpace> SketchRelation<S> {
    /// How far the geometry that `shape` gives is from the relation, where
    /// `value` is the canonical value of a dimension. `None` where that
    /// geometry does not decide it.
    pub fn residual(
        &self,
        shape: impl Fn(&Operand<S>) -> Option<Shape>,
        value: Option<f64>,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let shape = |operand: &Operand<S>| match operand {
            Operand::Frame(frame) => Shape::of_frame(*frame),
            other => shape(other),
        };
        let entity = |id: &S::Entity| shape(&Operand::Entity(id.clone()));
        match self {
            Self::Coincident { a, b } => shape(a)?.meets(shape(b)?, tolerance),
            Self::Concentric { a, b } => shape(a)?.concentric(shape(b)?, tolerance),
            Self::Collinear { a, b } => shape(a)?.collinear(shape(b)?, tolerance),
            Self::Parallel { a, b } => {
                Some(shape(a)?.line()?.parallel(shape(b)?.line()?, tolerance))
            }
            Self::Perpendicular { a, b } => Some(
                shape(a)?
                    .line()?
                    .perpendicular(shape(b)?.line()?, tolerance),
            ),
            Self::Tangent { a, b, .. } => shape(a)?.tangent(shape(b)?, tolerance),
            Self::Horizontal { a, b: None } => Some(shape(a)?.line()?.level(height, tolerance)),
            Self::Horizontal { a, b: Some(b) } => shape(a)?.beside(shape(b)?, height, tolerance),
            Self::Vertical { a, b: None } => Some(shape(a)?.line()?.level(width, tolerance)),
            Self::Vertical { a, b: Some(b) } => shape(a)?.beside(shape(b)?, width, tolerance),
            Self::Midpoint { point, of } => entity(point)?.halves(shape(of)?, tolerance),
            Self::Symmetric { a, b, about } => {
                shape(a)?.mirrors(shape(b)?, shape(about)?, tolerance)
            }
            Self::Equal { members } => Shape::equal(members.iter().map(&shape), tolerance),
            Self::EqualDistance {
                first: [a, b],
                second: [c, d],
            } => {
                let (first, second) = ([shape(a)?, shape(b)?], [shape(c)?, shape(d)?]);
                Shape::equally_apart(first, second, tolerance)
            }
            Self::Distance {
                a,
                b,
                along,
                doubled,
                sides,
                ..
            } => shape(a)?.at_distance(
                shape(b)?,
                along.as_ref(),
                (*doubled == Some(true), *sides),
                value?,
                tolerance,
            ),
            Self::Length { of, .. } => {
                let mut length = 0.0;
                for id in of {
                    length += entity(id)?.line()?.length?;
                }
                (!of.is_empty()).then_some(Residual::lengths(length, value?, tolerance))
            }
            Self::Angle {
                between: AngleOperands::Between([a, b]),
                ..
            } => {
                let (first, second) = (shape(a)?.line()?, shape(b)?.line()?);
                Some(first.at_angle(second, value?, tolerance))
            }
            Self::Radial { of, measure, .. } => entity(of)?.round(*measure, value?, tolerance),
            _ => None,
        }
    }
}

impl<'a, S: SketchSpace> StatedRelation<'a, S> {
    /// How far the geometry that `shape` gives is from the relation, where
    /// `value` is the canonical value of a dimension. `None` where that
    /// geometry does not decide it.
    pub fn residual(
        &self,
        shape: impl Fn(Place<'a, S::Entity>) -> Option<Shape>,
        value: Option<f64>,
        tolerance: &impl Tolerance,
    ) -> Option<Residual> {
        let entity = |id: &&'a S::Entity| shape((*id, None));
        let pair = |[a, b]: [Place<'a, S::Entity>; 2]| Some((shape(a)?, shape(b)?));
        let lines = |places| {
            let (a, b) = pair(places)?;
            Some((a.line()?, b.line()?))
        };
        match self {
            Self::Coincident(places) => {
                let shapes = places.iter().map(|place| shape(*place));
                let shapes = shapes.collect::<Option<Vec<_>>>()?;
                let on = shapes
                    .iter()
                    .position(|shape| matches!(shape, Shape::Point(_)))?;
                let others = shapes.iter().enumerate().filter(|(index, _)| *index != on);
                others
                    .map(|(_, other)| shapes[on].meets(*other, tolerance))
                    .reduce(|first, second| Some(first?.and(second?)))?
            }
            Self::Concentric(places) => {
                let (a, b) = pair(*places)?;
                a.concentric(b, tolerance)
            }
            Self::Coradial(places) => {
                let (a, b) = pair(*places)?;
                Some(
                    a.concentric(b, tolerance)?
                        .and(Shape::equal([Some(a), Some(b)], tolerance)?),
                )
            }
            Self::Collinear(places) => {
                let (a, b) = pair(*places)?;
                a.collinear(b, tolerance)
            }
            Self::Parallel(places) => {
                let (a, b) = lines(*places)?;
                Some(a.parallel(b, tolerance))
            }
            Self::Perpendicular(places) => {
                let (a, b) = lines(*places)?;
                Some(a.perpendicular(b, tolerance))
            }
            Self::Tangent([(a, _), (b, _)]) => entity(a)?.tangent(entity(b)?, tolerance),
            Self::Horizontal(a, None) => Some(shape(*a)?.line()?.level(height, tolerance)),
            Self::Horizontal(a, Some(b)) => shape(*a)?.beside(shape(*b)?, height, tolerance),
            Self::Vertical(a, None) => Some(shape(*a)?.line()?.level(width, tolerance)),
            Self::Vertical(a, Some(b)) => shape(*a)?.beside(shape(*b)?, width, tolerance),
            Self::Midpoint { point, of } => shape(*point)?.halves(entity(of)?, tolerance),
            Self::Symmetric { members, about } => {
                let (a, b) = pair(*members)?;
                a.mirrors(b, shape(*about)?, tolerance)
            }
            Self::Equal(places) => Shape::equal(places.map(&shape), tolerance),
            Self::EqualDistance([first, second]) => {
                let ((a, b), (c, d)) = (pair(*first)?, pair(*second)?);
                Shape::equally_apart([a, b], [c, d], tolerance)
            }
            Self::Distance {
                between,
                along,
                doubled,
                ..
            } => {
                let (a, b) = pair(*between)?;
                a.at_distance(b, Some(along), (*doubled, None), value?, tolerance)
            }
            Self::Length(of) => {
                let length = entity(of)?.line()?.length?;
                Some(Residual::lengths(length, value?, tolerance))
            }
            Self::Radial { of, measure } => {
                let value = value?;
                of.iter()
                    .map(|id| entity(id)?.round(*measure, value, tolerance))
                    .reduce(|first, second| Some(first?.and(second?)))?
            }
            Self::Angle(places) => {
                let (a, b) = lines(*places)?;
                Some(a.at_angle(b, value?, tolerance))
            }
            Self::AngleToAxis(line, axis) => {
                let axis = Shape::of_frame(*axis)?.line()?;
                Some(shape(*line)?.line()?.at_angle(axis, value?, tolerance))
            }
            Self::Curvature(_) | Self::Fixed(_) | Self::Sweep(_) | Self::Other(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
