// SPDX-License-Identifier: Apache-2.0
//! Cones, spheres and tori with positive numbers.
//!
//! A cone can have a negative half angle, a sphere and the tube of a torus a
//! negative radius, and a torus a reversed parameter frame. Many formats hold
//! only the positive form. It has the same points, at other parameters, and
//! its normal can point to the other side.

use std::borrow::Cow;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use super::{ConeSurface, SphereSurface, TorusSurface};
use crate::geometry::SolvedSurfaceGeometry;
use crate::scalar::Angle;
use crate::transform::Transform2;

/// The map from the parameters of a signed surface to those of its positive
/// form. Each coordinate maps to `sign · value + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UnsignedChart {
    sign: [f64; 2],
    offset: [f64; 2],
}

impl UnsignedChart {
    /// The factor of each coordinate, 1 or -1.
    #[must_use]
    pub const fn sign(self) -> [f64; 2] {
        self.sign
    }

    /// The term added to each coordinate.
    #[must_use]
    pub const fn offset(self) -> [f64; 2] {
        self.offset
    }

    /// Whether the normal of the positive form points to the other side: the
    /// map mirrors the parameter plane.
    #[must_use]
    pub fn reverses_normal(self) -> bool {
        self.sign[0] * self.sign[1] < 0.0
    }

    /// The images of the ends of a parameter interval of coordinate `axis`,
    /// and whether the interval runs the other way there.
    #[must_use]
    pub fn range(self, axis: usize, range: [f64; 2]) -> ([f64; 2], bool) {
        (
            range.map(|value| self.sign[axis] * value + self.offset[axis]),
            self.sign[axis] < 0.0,
        )
    }

    /// The map as a transform of the parameter plane.
    #[must_use]
    pub fn transform(self) -> Option<Transform2> {
        Transform2::affine([
            [self.sign[0], 0.0, self.offset[0]],
            [0.0, self.sign[1], self.offset[1]],
        ])
    }
}

impl ConeSurface {
    /// The half angle in `[-π/2, π/2]` that gives the same points at the same
    /// parameters. The section radius `radius + v·tan(angle)` repeats with
    /// period `π` in the angle.
    #[must_use]
    pub fn principal_half_angle(&self) -> f64 {
        let angle = self.half_angle().get();
        if angle.abs() <= FRAC_PI_2 {
            angle
        } else {
            angle - PI * (angle / PI).round()
        }
    }

    /// The cone with its half angle in `[0, π/2]`. Reversing the axis and the
    /// angle keeps the points, at `(-u, -v)`.
    fn unsigned(&self) -> Option<(Self, Option<UnsignedChart>)> {
        let angle = self.principal_half_angle();
        let reversed = angle < 0.0;
        if !reversed && angle == self.half_angle().get() {
            return None;
        }
        let frame = if reversed {
            self.frame().with_axis_reversed()
        } else {
            *self.frame()
        };
        let cone = Self::new(
            self.origin(),
            frame,
            self.radius(),
            self.ratio(),
            Angle::new(angle.abs())?,
        );
        let chart = UnsignedChart {
            sign: [-1.0, -1.0],
            offset: [0.0, 0.0],
        };
        Some((cone, reversed.then_some(chart)))
    }
}

impl SphereSurface {
    /// The sphere of positive radius, at `(u + π, -v)`.
    fn unsigned(&self) -> Option<(Self, UnsignedChart)> {
        let chart = UnsignedChart {
            sign: [1.0, -1.0],
            offset: [PI, 0.0],
        };
        let sphere = Self::new(self.center(), *self.frame(), self.radius().abs().into());
        (self.radius().get() < 0.0).then_some((sphere, chart))
    }
}

impl TorusSurface {
    /// The torus of positive tube radius in the standard parameter frame. A
    /// negative tube radius moves the points to `(u, v + π)`, a reversed frame
    /// to `(u + π, π - v)`, and both to `(u + π, 2π - v)`.
    fn unsigned(&self) -> Option<(Self, UnsignedChart)> {
        let (sign, offset) = match (
            self.parameter_frame_reversed(),
            self.minor_radius().get() < 0.0,
        ) {
            (false, false) => return None,
            (false, true) => ([1.0, 1.0], [0.0, PI]),
            (true, false) => ([1.0, -1.0], [PI, PI]),
            (true, true) => ([1.0, -1.0], [PI, TAU]),
        };
        let torus = Self::new(
            self.center(),
            *self.frame(),
            self.major_radius(),
            self.minor_radius().abs().into(),
        );
        Some((torus, UnsignedChart { sign, offset }))
    }
}

impl SolvedSurfaceGeometry {
    /// This surface with the numbers of a cone, a sphere or a torus positive
    /// and a torus in the standard parameter frame. The chart leads from the
    /// parameters of this surface to those of the result, and is `None` where
    /// they are the same.
    ///
    /// The surface below a placement stays as it is.
    #[must_use]
    pub fn unsigned(&self) -> (Cow<'_, Self>, Option<UnsignedChart>) {
        let unsigned = match self {
            Self::Cone(cone) => cone
                .unsigned()
                .map(|(cone, chart)| (Self::Cone(cone), chart)),
            Self::Sphere(sphere) => sphere
                .unsigned()
                .map(|(sphere, chart)| (Self::Sphere(sphere), Some(chart))),
            Self::Torus(torus) => torus
                .unsigned()
                .map(|(torus, chart)| (Self::Torus(torus), Some(chart))),
            Self::Plane(_)
            | Self::Cylinder(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Transformed(_)
            | Self::Unknown { .. } => None,
        };
        match unsigned {
            Some((surface, chart)) => (Cow::Owned(surface), chart),
            None => (Cow::Borrowed(self), None),
        }
    }
}

#[cfg(test)]
mod tests;
