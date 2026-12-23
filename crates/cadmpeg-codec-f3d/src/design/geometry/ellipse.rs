// SPDX-License-Identifier: Apache-2.0
//! Ellipses and elliptical arcs of a Sketch: points, exact rational spans and
//! certified chord tubes. The parameter is the eccentric angle in radians.

use super::nurbs_intersections::NurbsSpans;
use super::{
    angle_in_sweep, arrangement_circle_angles, directed_angle_parameter, point_distance,
    CertifiedCurveTube, MAX_SUBDIVISIONS,
};
use crate::design::sketches::SketchGeometry;
use cadmpeg_core::convert::{f64_from_index, truncate_f64_to_usize};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use std::f64::consts::{FRAC_PI_4, TAU};

/// Newton steps from the eccentric angle of a point to the angle of the
/// nearest point of the ellipse.
const NEAREST_POINT_STEPS: usize = 8;

/// Rational quadratic spans of one part of an ellipse. Each turns through a
/// quarter turn at most.
const QUADRATIC_SPANS: usize = 4;

/// Rounding slack of a chord tube, as a multiple of the coordinate scale.
const TUBE_ROUNDING_SLACK: f64 = 64.0 * f64::EPSILON;

/// A whole ellipse, or the part of it over `range`.
#[derive(Clone, Copy)]
pub(super) struct EllipseArc {
    center: Point2,
    major: [f64; 2],
    radii: [f64; 2],
    range: [f64; 2],
    closed: bool,
}

impl EllipseArc {
    /// The ellipse or elliptical arc that `geometry` is.
    pub(super) fn of(geometry: &SketchGeometry) -> Option<Self> {
        let SketchGeometry::Curve(PlanarCurve::Ellipse {
            center,
            major,
            radii,
            range,
        }) = geometry
        else {
            return None;
        };
        Some(Self {
            center: center.get(),
            major: major.get(),
            radii: radii.map(PositiveLength::get),
            range: range.map_or([0.0, TAU], |[start, end]| [start.get(), end.get()]),
            closed: range.is_none(),
        })
    }

    /// The part of the same ellipse over `range`.
    pub(super) fn part(self, range: [f64; 2]) -> Self {
        Self {
            range,
            closed: false,
            ..self
        }
    }

    pub(super) fn is_closed(&self) -> bool {
        self.closed
    }

    pub(super) fn range(&self) -> [f64; 2] {
        self.range
    }

    pub(super) fn smallest_radius(&self) -> f64 {
        self.radii[0].min(self.radii[1])
    }

    /// The largest radius, which also bounds the speed over the angle.
    pub(super) fn largest_radius(&self) -> f64 {
        self.radii[0].max(self.radii[1])
    }

    /// The point at `along` times the major axis and `across` times the
    /// minor axis, which lies a quarter turn counterclockwise of it.
    fn placed(&self, along: f64, across: f64) -> Point2 {
        let [u, v] = self.major;
        Point2::new(
            self.center.u + along * u - across * v,
            self.center.v + along * v + across * u,
        )
    }

    pub(super) fn point(&self, angle: f64) -> Point2 {
        self.placed(self.radii[0] * angle.cos(), self.radii[1] * angle.sin())
    }

    /// The angle of a point of the whole ellipse within `tolerance` of
    /// `point`.
    pub(super) fn angle_of(&self, point: Point2, tolerance: f64) -> Option<f64> {
        let [a, b] = self.radii;
        let [u, v] = self.major;
        let (du, dv) = (point.u - self.center.u, point.v - self.center.v);
        let (along, across) = (du * u + dv * v, dv * u - du * v);
        let distance = |angle: f64| (a * angle.cos() - along).hypot(b * angle.sin() - across);
        let mut angle = (across / b).atan2(along / a);
        let mut nearest = distance(angle);
        for _ in 0..NEAREST_POINT_STEPS {
            let (sin, cos) = angle.sin_cos();
            let (offset_along, offset_across) = (a * cos - along, b * sin - across);
            let slope = b * cos * offset_across - a * sin * offset_along;
            let bend = (a * sin).powi(2) + (b * cos).powi(2)
                - a * cos * offset_along
                - b * sin * offset_across;
            let next = angle - slope / bend;
            if !next.is_finite() {
                break;
            }
            let reached = distance(next);
            if reached >= nearest {
                break;
            }
            (angle, nearest) = (next, reached);
        }
        (nearest <= tolerance).then_some(angle)
    }

    /// The fraction of `range` at a point within `tolerance` of `point`.
    pub(super) fn fraction_of(
        &self,
        point: Point2,
        range: [f64; 2],
        tolerance: f64,
    ) -> Option<f64> {
        directed_angle_parameter(self.angle_of(point, tolerance)?, range[0], range[1])
    }

    /// Whether the part holds `point` within `tolerance`.
    pub(super) fn holds(&self, point: Point2, tolerance: f64) -> bool {
        self.angle_of(point, tolerance).is_some_and(|angle| {
            self.closed
                || angle_in_sweep(
                    angle,
                    self.range[0],
                    self.range[1],
                    tolerance / self.smallest_radius(),
                )
        }) || (!self.closed
            && self
                .range
                .iter()
                .any(|end| point_distance(self.point(*end), point) <= tolerance))
    }

    /// Whether three inner points of `other` lie on this part. Two parts with
    /// the same end points then coincide, because two distinct ellipses have
    /// at most four common points.
    pub(super) fn covers_interior_of(&self, other: &Self, tolerance: f64) -> bool {
        let [start, end] = other.range;
        [0.25, 0.5, 0.75]
            .into_iter()
            .all(|fraction| self.holds(other.point(start + (end - start) * fraction), tolerance))
    }

    /// The lowest and highest corners of the box of the whole ellipse.
    pub(super) fn bounds(&self) -> [Point2; 2] {
        let [a, b] = self.radii;
        let [u, v] = self.major;
        let (half_u, half_v) = ((a * u).hypot(b * v), (a * v).hypot(b * u));
        [
            Point2::new(self.center.u - half_u, self.center.v - half_v),
            Point2::new(self.center.u + half_u, self.center.v + half_v),
        ]
    }

    /// The exact rational quadratic spans of the part.
    pub(super) fn spans(&self) -> Option<NurbsSpans> {
        let [low, high] = [
            self.range[0].min(self.range[1]),
            self.range[0].max(self.range[1]),
        ];
        let count = f64_from_index(QUADRATIC_SPANS)?;
        let step = (high - low) / count;
        let weight = (step / 2.0).cos();
        if weight.is_nan() || weight <= 0.0 {
            return None;
        }
        let mut knots = vec![low; 3];
        let mut poles = vec![self.point(low)];
        let mut weights = vec![1.0];
        for index in 0..QUADRATIC_SPANS {
            let start = low + step * f64_from_index(index)?;
            let end = if index + 1 == QUADRATIC_SPANS {
                high
            } else {
                start + step
            };
            let middle = start + step / 2.0;
            poles.push(self.placed(
                self.radii[0] * middle.cos() / weight,
                self.radii[1] * middle.sin() / weight,
            ));
            poles.push(self.point(end));
            weights.extend([weight, 1.0]);
            knots.extend([end, end]);
        }
        knots.push(high);
        let curve = PcurveNurbs::from_lanes(2, knots, poles, Some(weights), false).ok()?;
        NurbsSpans::build(&curve)
    }

    /// Chords in the direction of the angle, each with a bound of its
    /// distance from the part it spans. A chord turns through less than the
    /// flattest part of the ellipse needs to clear its second neighbour.
    pub(super) fn tubes(&self, target_error: f64) -> Option<Vec<CertifiedCurveTube>> {
        let [start, end] = self.range;
        let sweep = end - start;
        let (small, large) = (self.smallest_radius(), self.largest_radius());
        let step = (8.0 * target_error / large)
            .sqrt()
            .min(FRAC_PI_4 * small / large);
        let count = (sweep.abs() / step).ceil().max(1.0);
        if !count.is_finite() || count > MAX_SUBDIVISIONS {
            return None;
        }
        let scale = self
            .bounds()
            .iter()
            .flat_map(|corner| [corner.u.abs(), corner.v.abs()])
            .fold(1.0_f64, f64::max);
        let error = large * (sweep / count).powi(2) / 8.0 + TUBE_ROUNDING_SLACK * scale;
        let at = |index: usize| Some(self.point(start + sweep * f64_from_index(index)? / count));
        (0..truncate_f64_to_usize(count)?)
            .map(|index| {
                Some(CertifiedCurveTube {
                    start: at(index)?,
                    end: at(index + 1)?,
                    error,
                })
            })
            .collect()
    }

    /// The direction in radians and the signed curvature with which the part
    /// leaves its start, or its end when `forward` is false.
    pub(super) fn ray(&self, forward: bool) -> (f64, f64) {
        let [start, end] = self.range;
        let (at, to) = if forward { (start, end) } else { (end, start) };
        let turn = if to >= at { 1.0 } else { -1.0 };
        let [a, b] = self.radii;
        let [u, v] = self.major;
        let (along, across) = (-turn * a * at.sin(), turn * b * at.cos());
        (
            (along * v + across * u).atan2(along * u - across * v),
            turn * a * b / along.hypot(across).powi(3),
        )
    }

    /// Twice the signed area that the part from `from` to `to` sweeps about
    /// `about`.
    pub(super) fn doubled_area(&self, from: f64, to: f64, about: Point2) -> f64 {
        let (start, end) = (self.point(from), self.point(to));
        let center = Point2::new(self.center.u - about.u, self.center.v - about.v);
        self.radii[0] * self.radii[1] * (to - from) + center.u * (end.v - start.v)
            - center.v * (end.u - start.u)
    }
}

/// A Sketch curve that closes by itself, with an angle as its parameter.
#[derive(Clone, Copy)]
pub(super) enum ClosedCurve {
    Circle {
        center: Point2,
        radius: PositiveLength,
    },
    Ellipse(EllipseArc),
}

impl ClosedCurve {
    pub(super) fn of(geometry: &SketchGeometry) -> Option<Self> {
        if let SketchGeometry::Curve(PlanarCurve::Circle { center, radius }) = geometry {
            return Some(Self::Circle {
                center: center.get(),
                radius: *radius,
            });
        }
        EllipseArc::of(geometry)
            .filter(EllipseArc::is_closed)
            .map(Self::Ellipse)
    }

    pub(super) fn smallest_radius(&self) -> f64 {
        match self {
            Self::Circle { radius, .. } => radius.get(),
            Self::Ellipse(ellipse) => ellipse.smallest_radius(),
        }
    }

    pub(super) fn point(&self, angle: f64) -> Point2 {
        match self {
            Self::Circle { center, radius } => Point2::new(
                center.u + radius.get() * angle.cos(),
                center.v + radius.get() * angle.sin(),
            ),
            Self::Ellipse(ellipse) => ellipse.point(angle),
        }
    }

    /// The ascending angles, from zero to a full turn, of the `nodes` on the
    /// curve.
    pub(super) fn angles(&self, nodes: &[Point2], tolerance: f64) -> Vec<f64> {
        match self {
            Self::Circle { center, radius } => {
                arrangement_circle_angles(nodes, *center, *radius, tolerance)
            }
            Self::Ellipse(ellipse) => {
                let mut angles = nodes
                    .iter()
                    .filter_map(|node| ellipse.angle_of(*node, tolerance))
                    .map(|angle| angle.rem_euclid(TAU))
                    .collect::<Vec<_>>();
                angles.sort_by(f64::total_cmp);
                angles.dedup_by(|right, left| {
                    *right - *left <= tolerance / ellipse.smallest_radius()
                });
                angles
            }
        }
    }
}

#[cfg(test)]
mod tests;
