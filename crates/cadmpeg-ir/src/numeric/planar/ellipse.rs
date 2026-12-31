// SPDX-License-Identifier: Apache-2.0
//! The place of a point on an ellipse of a plane.
//!
//! The point at the parameter `t` is `center + radii[0] cos t · major +
//! radii[1] sin t · minor`, where `minor` is `major` turned counterclockwise
//! by a right angle.

use crate::math::portable::Portable;
use crate::math::Point2;
use std::f64::consts::TAU;

/// The place of the point at `parameter` from the center, along the major and
/// the minor direction, and its derivative. The second derivative is the place
/// reversed.
#[must_use]
pub fn offsets([a, b]: [f64; 2], parameter: f64) -> [[f64; 2]; 2] {
    let (sin, cos) = parameter.portable_sin_cos();
    [[a * cos, b * sin], [-a * sin, b * cos]]
}

/// The distance along an ellipse for one radian of its parameter.
#[must_use]
pub fn speed(radii: [f64; 2], parameter: f64) -> f64 {
    let [_, [x, y]] = offsets(radii, parameter);
    x.portable_hypot(y)
}

/// The parameter in `[0, 2π)` at which an ellipse passes nearest to `point`.
/// `None` where it passes farther than `tolerance`.
#[must_use]
pub fn parameter(
    point: Point2,
    center: Point2,
    [ux, uy]: [f64; 2],
    [major_r, minor_r]: [f64; 2],
    tolerance: f64,
) -> Option<f64> {
    let du = point.u - center.u;
    let dv = point.v - center.v;
    let local_x = du * ux + dv * uy;
    let local_y = -du * uy + dv * ux;
    let mut angle = if local_x == 0.0 && local_y == 0.0 {
        0.0
    } else {
        (local_y / minor_r).portable_atan2(local_x / major_r)
    };
    let dist2 = |theta: f64| {
        let [[x, y], _] = offsets([major_r, minor_r], theta);
        let ex = x - local_x;
        let ey = y - local_y;
        ex * ex + ey * ey
    };
    let mut best_d2 = dist2(angle);
    for _ in 0..4 {
        let [[x, y], [tx, ty]] = offsets([major_r, minor_r], angle);
        let rx = x - local_x;
        let ry = y - local_y;
        let grad = rx * tx + ry * ty;
        let hess = tx * tx + ty * ty - rx * x - ry * y;
        let denom = if hess > 0.0 { hess } else { tx * tx + ty * ty };
        if denom <= 0.0 {
            break;
        }
        let next = angle - grad / denom;
        let next_d2 = dist2(next);
        if next_d2 <= best_d2 {
            angle = next;
            best_d2 = next_d2;
        } else {
            break;
        }
    }
    (best_d2.sqrt() <= tolerance).then(|| angle.rem_euclid(TAU))
}

#[cfg(test)]
mod tests;
