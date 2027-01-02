// SPDX-License-Identifier: Apache-2.0
//! The values that a linear function has on the curves of a sketch, such as
//! the distance from an axis or the distance between two planes.

use std::f64::consts::{PI, TAU};
use std::ops::Sub;

use crate::design::construction::FrameValue;
use crate::design::ops::sketch::PlanarCurve;
use crate::math::portable::Portable;
use crate::math::{Point2, Point3, Vector3};
use crate::scalar::FinitePoint2;
use crate::scalar::{Angle, PositiveLength};

/// The function `constant + slope[0] * u + slope[1] * v` of the coordinates
/// `(u, v)` of a sketch.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinearForm {
    /// The value at the origin of the sketch.
    pub constant: f64,
    /// The rates along the axes of the sketch.
    pub slope: [f64; 2],
}

/// The signs that a linear function has on some curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// The function is zero on all of them.
    On,
    /// It is positive on some of them and negative on none.
    Positive,
    /// It is negative on some of them and positive on none.
    Negative,
    /// It has both signs.
    Both,
}

impl Side {
    /// The side of the values from `low` to `high`, where a value within
    /// `tolerance` of zero has no sign.
    pub fn of([low, high]: [f64; 2], tolerance: f64) -> Self {
        match (low < -tolerance, high > tolerance) {
            (false, false) => Self::On,
            (false, true) => Self::Positive,
            (true, false) => Self::Negative,
            (true, true) => Self::Both,
        }
    }

    /// The side of all `values` together, by the rule of [`Self::of`].
    pub fn of_values(values: impl IntoIterator<Item = f64>, tolerance: f64) -> Self {
        values
            .into_iter()
            .map(|value| Self::of([value; 2], tolerance))
            .fold(Self::On, Self::and)
    }

    /// Whether the one sign is positive. `None` for no sign and for both.
    pub fn positive(self) -> Option<bool> {
        match self {
            Self::Positive => Some(true),
            Self::Negative => Some(false),
            Self::On | Self::Both => None,
        }
    }

    /// The side of the curves of both sides together.
    #[must_use]
    pub fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::On, side) | (side, Self::On) => side,
            (first, second) if first == second => first,
            _ => Self::Both,
        }
    }
}

impl Sub for LinearForm {
    type Output = Self;

    fn sub(self, other: Self) -> Self {
        Self {
            constant: self.constant - other.constant,
            slope: [
                self.slope[0] - other.slope[0],
                self.slope[1] - other.slope[1],
            ],
        }
    }
}

impl LinearForm {
    /// The function on the plane of `frame` that has the `value` at its origin
    /// and changes by `gradient` in model space.
    pub fn on_plane(frame: &FrameValue, value: f64, gradient: Vector3) -> Self {
        Self {
            constant: value,
            slope: [frame.x_axis, frame.y_axis].map(|axis| gradient.dot(Vector3::from(axis))),
        }
    }

    /// The rate at which a turn about the axis through `origin` moves a point
    /// of the plane of `frame` along the normal of the plane. For an axis in
    /// the plane with a unit `direction` it is the distance from the axis,
    /// positive on the side that a positive turn moves toward the normal.
    pub fn toward_normal(frame: &FrameValue, origin: Point3, direction: Vector3) -> Self {
        let gradient = Vector3::from(frame.z_axis).cross(direction);
        let offset = frame.origin.get().vector_from(origin);
        Self::on_plane(frame, gradient.dot(offset), gradient)
    }

    /// Like [`Self::toward_normal`], after normalizing `direction` and checking
    /// orthogonality to `frame`'s normal (and optionally in-plane origin offset).
    pub fn toward_normal_in_plane(
        frame: &FrameValue,
        origin: Point3,
        direction: Vector3,
        dir_tol: f64,
        plane_tol: Option<f64>,
    ) -> Option<Self> {
        let direction = direction.unit()?;
        let normal = Vector3::from(frame.z_axis);
        let in_plane = plane_tol
            .is_none_or(|tol| origin.vector_from(frame.origin.get()).dot(normal).abs() <= tol);
        (direction.dot(normal).abs() <= dir_tol && in_plane)
            .then(|| Self::toward_normal(frame, origin, direction))
    }

    /// The distance along `travel` from a point of the plane of `frame` to the
    /// plane through `origin` with a unit `normal`. `None` where the cosine
    /// between the two is at most `least_cosine`: the travel does not cross
    /// the plane.
    pub fn along_to_plane(
        frame: &FrameValue,
        travel: Vector3,
        (origin, normal): (Point3, Vector3),
        least_cosine: f64,
    ) -> Option<Self> {
        let cosine = normal.dot(travel);
        (cosine.abs() > least_cosine).then(|| {
            let gradient = normal.scale(-1.0 / cosine);
            let offset = frame.origin.get().vector_from(origin);
            Self::on_plane(frame, gradient.dot(offset), gradient)
        })
    }

    /// The distance from the line through `origin` with a unit `direction` in
    /// the coordinates of the sketch, positive on the left of the direction.
    pub fn left_of(origin: Point2, direction: [f64; 2]) -> Self {
        let [along_u, along_v] = direction;
        Self {
            constant: along_v * origin.u - along_u * origin.v,
            slope: [-along_v, along_u],
        }
    }

    /// The value at `point`.
    pub fn at(self, point: Point2) -> f64 {
        self.constant + self.slope[0] * point.u + self.slope[1] * point.v
    }

    /// The least and the greatest value on `curve`. The poles of a spline
    /// bound its values, which can have a smaller range. `None` for an
    /// unbounded or a spatial curve, a hyperbola, and a spline with a negative
    /// weight.
    pub fn range(self, curve: &PlanarCurve) -> Option<[f64; 2]> {
        match curve {
            PlanarCurve::Point(point) => self.hull([point.get()]),
            PlanarCurve::Line { start, end } => self.hull([start.get(), end.get()]),
            PlanarCurve::Circle { center, radius } => {
                Some(self.ellipse(*center, [1.0, 0.0], [*radius; 2], None))
            }
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => Some(self.ellipse(*center, [1.0, 0.0], [*radius; 2], Some([*start, *end]))),
            PlanarCurve::Ellipse {
                center,
                major,
                radii,
                range,
            } => Some(self.ellipse(*center, major.get(), *radii, *range)),
            PlanarCurve::Nurbs(curve) => {
                let poles = curve.pole_rows();
                (0..poles.count())
                    .all(|pole| poles.weight_at(pole).is_none_or(|weight| weight > 0.0))
                    .then(|| self.hull(poles.points().into_iter().map(FinitePoint2::get)))?
            }
            PlanarCurve::Parabola { .. } => {
                self.range(&PlanarCurve::Nurbs(curve.parabola_spline()?))
            }
            PlanarCurve::InfiniteLine { .. }
            | PlanarCurve::Hyperbola { .. }
            | PlanarCurve::Spatial(_) => None,
        }
    }

    /// The least and the greatest value on `curves`. `None` for no curve, and
    /// where one has no [`Self::range`].
    pub fn range_over<'a>(
        self,
        curves: impl IntoIterator<Item = &'a PlanarCurve>,
    ) -> Option<[f64; 2]> {
        curves
            .into_iter()
            .map(|curve| self.range(curve))
            .reduce(|first, second| {
                let ([low, high], [least, greatest]) = (first?, second?);
                Some([low.min(least), high.max(greatest)])
            })?
    }

    /// The side of `curve`, where a value within `tolerance` of zero has no
    /// sign. `None` where the curve has no [`Self::range`], and for a spline
    /// with poles on both sides, which can itself be on one side.
    pub fn side(self, curve: &PlanarCurve, tolerance: f64) -> Option<Side> {
        let side = Side::of(self.range(curve)?, tolerance);
        (side != Side::Both || !matches!(curve, PlanarCurve::Nurbs(_))).then_some(side)
    }

    /// The [`Self::side`] of `curves` together; a point bounds nothing. `None`
    /// where a curve has no side.
    pub fn side_over<'a>(
        self,
        curves: impl IntoIterator<Item = &'a PlanarCurve>,
        tolerance: f64,
    ) -> Option<Side> {
        curves
            .into_iter()
            .filter(|curve| !matches!(curve, PlanarCurve::Point(_)))
            .try_fold(Side::On, |side, curve| {
                Some(side.and(self.side(curve, tolerance)?))
            })
    }

    /// The least and the greatest value on `points`. `None` for no point.
    pub fn hull(self, points: impl IntoIterator<Item = Point2>) -> Option<[f64; 2]> {
        points
            .into_iter()
            .map(|point| [self.at(point); 2])
            .reduce(|[low, high], [value, _]| [low.min(value), high.max(value)])
    }

    fn ellipse(
        self,
        center: FinitePoint2,
        [major_u, major_v]: [f64; 2],
        [major_radius, minor_radius]: [PositiveLength; 2],
        range: Option<[Angle; 2]>,
    ) -> [f64; 2] {
        let middle = self.at(center.get());
        let cos = major_radius.get() * (self.slope[0] * major_u + self.slope[1] * major_v);
        let sin = minor_radius.get() * (self.slope[1] * major_u - self.slope[0] * major_v);
        let reach = cos.portable_hypot(sin);
        let whole = [middle - reach, middle + reach];
        let Some([start, end]) = range.map(|range| range.map(Angle::get)) else {
            return whole;
        };
        let sweep = (end - start).rem_euclid(TAU);
        if sweep == 0.0 || end - start >= TAU {
            return whole;
        }
        let at = |parameter: f64| {
            let (along_minor, along_major) = parameter.portable_sin_cos();
            middle + cos * along_major + sin * along_minor
        };
        let (first, last) = (at(start), at(start + sweep));
        let peak = sin.portable_atan2(cos);
        let passes = |parameter: f64| (parameter - start).rem_euclid(TAU) <= sweep;
        [
            if passes(peak + PI) {
                whole[0]
            } else {
                first.min(last)
            },
            if passes(peak) {
                whole[1]
            } else {
                first.max(last)
            },
        ]
    }
}

#[cfg(test)]
mod tests;
