// SPDX-License-Identifier: Apache-2.0
//! Bound a patch of a torus between two circles about its axis and two circles
//! of its tube, as a fillet along a circular edge makes.
//!
//! A coordinate is extreme on such a patch on its boundary, or at a point of
//! the patch where the normal of the torus lies along that coordinate.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::geometry::analytic::{CircleCurve, TorusSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Sense;
use std::f64::consts::{PI, TAU};

const LENGTH_TOLERANCE: f64 = 1.0e-6;
const ANGLE_TOLERANCE: f64 = 1.0e-9;

/// A circular arc as the loop of a face runs along it.
pub(super) struct Side {
    center: Point3,
    axis: Vector3,
    radius: f64,
    middle: Point3,
    /// The direction of the loop at `middle`.
    along: Vector3,
    half_sweep: f64,
}

impl Side {
    /// The arc of `circle` over `range`, which the loop enters at `from`.
    /// `None` for a whole turn, and when `from` is no end of the arc.
    pub(super) fn of(circle: &CircleCurve, [low, high]: [f64; 2], from: Point3) -> Option<Self> {
        let sweep = high - low;
        let is_arc = sweep > 0.0 && sweep < TAU;
        if !is_arc {
            return None;
        }
        let center = circle.center().get();
        let radius = circle.radius().get();
        let axis = *circle.frame().axis().as_raw();
        let u = *circle.frame().reference().as_raw();
        let v = axis.cross(u);
        let at = |t: f64| {
            let (cosine, sine) = (t.cos(), t.sin());
            let dir = Vector3::new(
                u.x * cosine + v.x * sine,
                u.y * cosine + v.y * sine,
                u.z * cosine + v.z * sine,
            );
            center.translated(dir, radius)
        };
        let enters = |t: f64| at(t).distance(from) <= LENGTH_TOLERANCE;
        let direction = match (enters(low), enters(high)) {
            (true, false) => 1.0,
            (false, true) => -1.0,
            _ => return None,
        };
        let middle = f64::midpoint(low, high);
        let (cosine, sine) = (middle.cos(), -middle.sin());
        let along = Vector3::new(
            v.x * cosine + u.x * sine,
            v.y * cosine + u.y * sine,
            v.z * cosine + u.z * sine,
        )
        .scale(direction);
        Some(Self {
            center,
            axis,
            radius,
            middle: at(middle),
            along,
            half_sweep: sweep / 2.0,
        })
    }
}

/// `angle` between minus and plus half a turn.
fn wrapped(angle: f64) -> f64 {
    f64::rem_euclid(angle + PI, TAU) - PI
}

fn agree(a: f64, b: f64) -> bool {
    wrapped(a - b).abs() <= ANGLE_TOLERANCE
}

struct Chart {
    center: Point3,
    axis: Vector3,
    u: Vector3,
    v: Vector3,
    major: f64,
    minor: f64,
}

impl Chart {
    /// The direction from the axis at the turn `turn`.
    fn radial(&self, turn: f64) -> Vector3 {
        let (cosine, sine) = (turn.cos(), turn.sin());
        Vector3::new(
            self.u.x * cosine + self.v.x * sine,
            self.u.y * cosine + self.v.y * sine,
            self.u.z * cosine + self.v.z * sine,
        )
    }

    /// The direction out of the tube.
    fn outward(&self, [turn, tube]: [f64; 2]) -> Vector3 {
        let radial = self.radial(turn);
        let (cosine, sine) = (tube.cos(), tube.sin());
        Vector3::new(
            radial.x * cosine + self.axis.x * sine,
            radial.y * cosine + self.axis.y * sine,
            radial.z * cosine + self.axis.z * sine,
        )
    }

    fn point(&self, angles: [f64; 2]) -> Point3 {
        self.center
            .translated(self.radial(angles[0]), self.major)
            .translated(self.outward(angles), self.minor)
    }

    /// The turn about the axis and the angle around the tube of a point.
    fn angles(&self, point: Point3) -> [f64; 2] {
        let from_center = point.vector_from(self.center);
        let [x, y] = [from_center.dot(self.u), from_center.dot(self.v)];
        let height = from_center.dot(self.axis);
        [y.atan2(x), height.atan2(x.hypot(y) - self.major)]
    }

    fn holds(&self, point: Point3) -> bool {
        self.point(self.angles(point)).distance(point) <= LENGTH_TOLERANCE
    }

    fn is_about_axis(&self, side: &Side) -> bool {
        let off = side.center.vector_from(self.center).cross(self.axis);
        side.axis.cross(self.axis).norm() <= ANGLE_TOLERANCE
            && off.norm() <= LENGTH_TOLERANCE
            && self.holds(side.middle)
    }

    fn is_around_tube(&self, side: &Side) -> bool {
        let radial = self.radial(self.angles(side.middle)[0]);
        let center = self.center.translated(radial, self.major);
        side.axis.dot(self.axis).abs() <= ANGLE_TOLERANCE
            && side.axis.dot(radial).abs() <= ANGLE_TOLERANCE
            && side.center.distance(center) <= LENGTH_TOLERANCE
            && (side.radius - self.minor).abs() <= LENGTH_TOLERANCE
    }
}

/// The points of the face at which a coordinate can be extreme off `sides`,
/// the arcs of its one loop. `None` when the arcs are no such patch, and when
/// the loop leaves the patch out of the face.
pub(super) fn extremes(torus: &TorusSurface, sense: Sense, sides: &[Side]) -> Option<Vec<Point3>> {
    let axis = *torus.frame().axis().as_raw();
    let u = *torus.frame().reference().as_raw();
    let chart = Chart {
        center: torus.center().get(),
        axis,
        u,
        v: axis.cross(u),
        major: torus.major_radius().get(),
        minor: torus.minor_radius().get().abs(),
    };
    if sides.len() != 4 {
        return None;
    }
    let (about, around): (Vec<_>, Vec<_>) =
        sides.iter().partition(|side| chart.is_about_axis(side));
    let ([lower, upper], [start, end]) = (about.as_slice(), around.as_slice()) else {
        return None;
    };
    if !(chart.is_around_tube(start) && chart.is_around_tube(end)) {
        return None;
    }
    let [lower_at, upper_at, start_at, end_at] =
        [lower, upper, start, end].map(|side| chart.angles(side.middle));
    let [turn, tube] = [lower_at[0], start_at[1]];
    let half = [lower.half_sweep, start.half_sweep];
    let turn_offsets = [start_at, end_at].map(|angles| wrapped(angles[0] - turn));
    let tube_offsets = [lower_at, upper_at].map(|angles| wrapped(angles[1] - tube));
    // Whether two opposite sides lie half a sweep on either side of the middle.
    let bound = |[first, second]: [f64; 2], half: f64| {
        half < PI
            && first * second < 0.0
            && (first.abs() - half).abs() <= ANGLE_TOLERANCE
            && (second.abs() - half).abs() <= ANGLE_TOLERANCE
    };
    // A tube wider than its center circle crosses the axis, and the angles are
    // those of the sheet before the axis.
    let farthest = (wrapped(tube).abs() + half[1]).min(PI);
    let is_off_axis = chart.major + chart.minor * farthest.cos() > LENGTH_TOLERANCE;
    let is_patch = is_off_axis
        && agree(turn, upper_at[0])
        && agree(tube, end_at[1])
        && agree(half[0], upper.half_sweep)
        && agree(half[1], end.half_sweep)
        && bound(turn_offsets, half[0])
        && bound(tube_offsets, half[1]);
    // A loop runs counterclockwise about the normal of its face, so the face
    // lies to the left of each side.
    let is_inside = |side: &Side, angles: [f64; 2], offset: f64| {
        let out = chart.outward(angles);
        let normal = match sense {
            Sense::Forward => out,
            Sense::Reversed => out.scale(-1.0),
        };
        let around_tube = chart.outward([angles[0], angles[1] + PI / 2.0]);
        normal.cross(side.along).dot(around_tube) * offset < 0.0
    };
    if !is_patch
        || !is_inside(lower, lower_at, tube_offsets[0])
        || !is_inside(upper, upper_at, tube_offsets[1])
    {
        return None;
    }
    let mut points = Vec::new();
    for coordinate in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].map(Vector3::from) {
        let [x, y] = [coordinate.dot(chart.u), coordinate.dot(chart.v)];
        let along = y.atan2(x);
        let tilt = coordinate.dot(chart.axis).atan2(x.hypot(y));
        points.extend(
            [
                [along, tilt],
                [along, tilt + PI],
                [along + PI, PI - tilt],
                [along + PI, -tilt],
            ]
            .into_iter()
            .filter(|angles| {
                wrapped(angles[0] - turn).abs() <= half[0] + ANGLE_TOLERANCE
                    && wrapped(angles[1] - tube).abs() <= half[1] + ANGLE_TOLERANCE
            })
            .map(|angles| chart.point(angles)),
        );
    }
    Some(points)
}

#[cfg(test)]
mod tests;
