// SPDX-License-Identifier: Apache-2.0
//! The curves of a plane and of the analytic surfaces of revolution along
//! which one surface parameter is constant.
//!
//! [`surface_isocurve`](crate::eval::surface_isocurve) also covers the spline
//! surfaces.

use super::analytic::{CircleCurve, EllipseCurve, LineCurve};
use super::nurbs::SurfaceParameterAxis;
use super::revolved::{RevolvedForm, RevolvedProfile};
use super::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use crate::math::portable::Portable;
use crate::math::{Point2, Point3};
use crate::scalar::PositiveLength;
use crate::units::{FinitePoint3, OrthonormalFrame3, UnitVector3};

/// The points of a surface with one constant parameter, over the other
/// parameter `t` of the surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Isoline {
    /// The points `origin + speed·t·direction`.
    Line {
        /// The point at `t = 0`.
        origin: Point3,
        /// The direction in which `t` increases.
        direction: UnitVector3,
        /// The length of the line for a parameter change of one.
        speed: f64,
    },
    /// The points `center + a·cos t·x + b·sin t·y`, where `x` is the reference
    /// direction of `frame` and `y` its binormal.
    Conic {
        /// The center.
        center: Point3,
        /// The axis, and the direction at `t = 0` for a positive `a`.
        frame: OrthonormalFrame3,
        /// `a` and `b`, which have the same sign. They are equal on a circle.
        semiaxes: [f64; 2],
    },
}

/// The curve of an isoline with the map from the surface parameter to the
/// parameter of the curve.
#[derive(Debug, Clone, PartialEq)]
pub struct IsolineCurve {
    /// The curve.
    pub geometry: SolvedCurveGeometry,
    speed: f64,
    shift: f64,
}

impl IsolineCurve {
    /// A curve that has the surface parameter as its own.
    pub(crate) const fn on_surface_parameter(geometry: SolvedCurveGeometry) -> Self {
        Self {
            geometry,
            speed: 1.0,
            shift: 0.0,
        }
    }

    /// The parameter of the curve at the surface parameter `t`.
    #[must_use]
    pub fn parameter(&self, t: f64) -> f64 {
        // Without fusion, so that a line starts at exactly zero.
        self.speed * t + self.shift
    }
}

impl Isoline {
    /// The isoline of `surface` on which the parameter `fixed` is `at`. A
    /// surface that is no plane, cylinder, cone, sphere or torus has none.
    #[must_use]
    pub fn of(
        surface: &SolvedSurfaceGeometry,
        fixed: SurfaceParameterAxis,
        at: f64,
    ) -> Option<Self> {
        if let SolvedSurfaceGeometry::Plane(plane) = surface {
            let (origin, direction) = match fixed {
                SurfaceParameterAxis::U => (Point2::new(at, 0.0), plane.frame().binormal()),
                SurfaceParameterAxis::V => (Point2::new(0.0, at), *plane.frame().reference()),
            };
            return Some(Self::Line {
                origin: plane.point(origin),
                direction,
                speed: 1.0,
            });
        }
        RevolvedForm::of(surface)?.isoline(fixed, at)
    }

    /// The point at the surface parameter `t`.
    #[must_use]
    pub fn point(&self, t: f64) -> Point3 {
        match *self {
            Self::Line {
                origin,
                direction,
                speed,
            } => origin.translated(*direction.as_raw(), speed * t),
            Self::Conic {
                center,
                frame,
                semiaxes: [first, second],
            } => {
                let (sine, cosine) = t.portable_sin_cos();
                center
                    .translated(*frame.reference().as_raw(), first * cosine)
                    .translated(*frame.binormal().as_raw(), second * sine)
            }
        }
    }

    /// The complete curve. A line starts at the surface parameter
    /// `line_start`. An isoline of radius zero is only a point and has no
    /// curve. A pole of a sphere has a circle whose radius is of rounding size
    /// in place of zero, because its angle is a rounded right angle.
    #[must_use]
    pub fn curve(&self, line_start: f64) -> Option<IsolineCurve> {
        match *self {
            Self::Line {
                direction, speed, ..
            } => {
                let origin = FinitePoint3::new(self.point(line_start))?;
                Some(IsolineCurve {
                    geometry: SolvedCurveGeometry::Line(LineCurve::new(origin, direction)),
                    speed,
                    shift: 0.0 - speed * line_start,
                })
            }
            Self::Conic {
                center,
                mut frame,
                semiaxes,
            } => {
                let center = FinitePoint3::new(center)?;
                // A negative semiaxis starts on the other side of the axis and
                // turns in the same direction.
                if semiaxes[0] < 0.0 {
                    frame.reverse_reference();
                }
                let first = PositiveLength::new(semiaxes[0].abs())?;
                let (geometry, shift) = if semiaxes[0] == semiaxes[1] {
                    let circle = CircleCurve::new(center, frame, first);
                    (SolvedCurveGeometry::Circle(circle), 0.0)
                } else {
                    let second = PositiveLength::new(semiaxes[1].abs())?;
                    let (ellipse, shift) =
                        EllipseCurve::from_semiaxes(center, frame, [first, second]);
                    (SolvedCurveGeometry::Ellipse(ellipse), shift)
                };
                Some(IsolineCurve {
                    geometry,
                    speed: 1.0,
                    shift,
                })
            }
        }
    }
}

impl RevolvedForm {
    /// The curve on which the parameter `fixed` is `at`: the profile at an
    /// angle, or the section across the axis at a constant `v`.
    #[must_use]
    pub fn isoline(&self, fixed: SurfaceParameterAxis, at: f64) -> Option<Isoline> {
        let ratio = match self.profile {
            RevolvedProfile::Ruled { ratio, .. } => ratio,
            RevolvedProfile::Circular { .. } => 1.0,
        };
        if fixed == SurfaceParameterAxis::V {
            let radius = self.radius_at(at);
            return Some(Isoline::Conic {
                center: self.origin.translated(self.z, self.height_at(at)),
                frame: OrthonormalFrame3::new(self.z, self.x)?,
                semiaxes: [radius, radius * ratio],
            });
        }
        let (sine, cosine) = at.portable_sin_cos();
        let radial = self.x.scale(cosine) + self.y.scale(ratio * sine);
        match self.profile {
            RevolvedProfile::Ruled { radius, slope, .. } => {
                let (direction, speed) = if slope == 0.0 {
                    (UnitVector3::new(self.z)?, 1.0)
                } else {
                    let along = radial.scale(slope) + self.z;
                    let (direction, speed) = UnitVector3::normalized_with_length(along)?;
                    (direction, speed.get())
                };
                Some(Isoline::Line {
                    origin: self.origin.translated(radial, radius),
                    direction,
                    speed,
                })
            }
            RevolvedProfile::Circular { offset, radius } => Some(Isoline::Conic {
                center: self.origin.translated(radial, offset),
                frame: OrthonormalFrame3::new(radial.cross(self.z), radial)?,
                semiaxes: [radius; 2],
            }),
        }
    }
}

#[cfg(test)]
mod tests;
