// SPDX-License-Identifier: Apache-2.0
//! The form that the analytic surfaces of revolution share.

use super::analytic::{ConeSurface, CylinderSurface, SphereSurface, TorusSurface};
use super::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::{Point3, Vector3};
use crate::units::{FinitePoint3, OrthonormalFrame3};

/// A cylinder, a cone, a sphere or a torus as the points
/// `origin + ρ(v)·(cos u·x + ratio·sin u·y) + h(v)·z`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevolvedForm {
    /// The origin of the frame, on the axis.
    pub origin: Point3,
    /// The direction at the angle zero.
    pub x: Vector3,
    /// The direction at a quarter turn.
    pub y: Vector3,
    /// The direction of the axis.
    pub z: Vector3,
    /// The signed radius `ρ` and the height `h` over `v`.
    pub profile: RevolvedProfile,
}

/// The curve that a [`RevolvedForm`] turns about its axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RevolvedProfile {
    /// `ρ(v) = radius + slope·v` and `h(v) = v`: a cylinder or a cone. Past
    /// the apex of a cone `ρ` is negative.
    Ruled {
        /// The radius at the origin.
        radius: f64,
        /// The change of the radius with the height.
        slope: f64,
        /// The length of the second semiaxis of a section for a first
        /// semiaxis of one.
        ratio: f64,
    },
    /// `ρ(v) = offset + radius·cos v` and `h(v) = radius·sin v`, with a ratio
    /// of one: a sphere or a torus.
    Circular {
        /// The signed distance from the axis to the center of the profile:
        /// zero on a sphere, negative on a torus with a reversed parameter
        /// frame.
        offset: f64,
        /// The signed radius of the profile.
        radius: f64,
    },
}

impl RevolvedForm {
    /// The form about the axis of `frame`, with the angle zero at its reference
    /// direction.
    #[must_use]
    pub fn new(origin: FinitePoint3, frame: &OrthonormalFrame3, profile: RevolvedProfile) -> Self {
        let z = *frame.axis().as_raw();
        let x = *frame.reference().as_raw();
        Self {
            origin: origin.get(),
            x,
            y: z.cross(x),
            z,
            profile,
        }
    }

    /// The form of `geometry`, or `None` for another kind of surface.
    #[must_use]
    pub fn of(geometry: &SolvedSurfaceGeometry) -> Option<Self> {
        match geometry {
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(cylinder.into()),
            SolvedSurfaceGeometry::Cone(cone) => Some(cone.into()),
            SolvedSurfaceGeometry::Sphere(sphere) => Some(sphere.into()),
            SolvedSurfaceGeometry::Torus(torus) => Some(torus.into()),
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Nurbs(_)
            | SolvedSurfaceGeometry::Polygonal(_)
            | SolvedSurfaceGeometry::Transformed(_)
            | SolvedSurfaceGeometry::Unknown { .. } => None,
        }
    }

    /// The signed radius `ρ` at the second parameter `v`.
    #[must_use]
    pub fn radius_at(&self, v: f64) -> f64 {
        match self.profile {
            RevolvedProfile::Ruled { radius, slope, .. } => slope.mul_add(v, radius),
            RevolvedProfile::Circular { offset, radius } => {
                radius.mul_add(v.portable_cos(), offset)
            }
        }
    }

    /// The height `h` at the second parameter `v`.
    #[must_use]
    pub fn height_at(&self, v: f64) -> f64 {
        match self.profile {
            RevolvedProfile::Ruled { .. } => v,
            RevolvedProfile::Circular { radius, .. } => radius * v.portable_sin(),
        }
    }
}

/// Largest signed radius, per unit of the lengths that make it up and at least
/// per millimetre, at which a section of a [`RevolvedForm`] counts as a point.
/// The latitude of a point near a pole of a sphere is known to about the square
/// root of the rounding error.
const EPS_POLE: f64 = 1.0e-7;

impl RevolvedForm {
    /// Whether the section at the second parameter `v` is a point on the axis:
    /// a pole of a sphere or a torus, or the apex of a cone. The angle has no
    /// value there.
    #[must_use]
    pub fn is_pole(&self, v: f64) -> bool {
        let scale = match self.profile {
            RevolvedProfile::Ruled { slope: 0.0, .. } => return false,
            RevolvedProfile::Ruled { radius, .. } => radius.abs(),
            RevolvedProfile::Circular { offset, radius } => offset.abs().max(radius.abs()),
        };
        self.radius_at(v).abs() <= EPS_POLE * scale.max(1.0)
    }
}

impl From<&CylinderSurface> for RevolvedForm {
    fn from(cylinder: &CylinderSurface) -> Self {
        let profile = RevolvedProfile::Ruled {
            radius: cylinder.radius().get(),
            slope: 0.0,
            ratio: 1.0,
        };
        Self::new(cylinder.origin(), cylinder.frame(), profile)
    }
}

impl From<&ConeSurface> for RevolvedForm {
    fn from(cone: &ConeSurface) -> Self {
        let profile = RevolvedProfile::Ruled {
            radius: cone.radius().get(),
            slope: cone.half_angle().get().portable_tan(),
            ratio: cone.ratio().get(),
        };
        Self::new(cone.origin(), cone.frame(), profile)
    }
}

impl From<&SphereSurface> for RevolvedForm {
    fn from(sphere: &SphereSurface) -> Self {
        let profile = RevolvedProfile::Circular {
            offset: 0.0,
            radius: sphere.radius().get(),
        };
        Self::new(sphere.center(), sphere.frame(), profile)
    }
}

impl From<&TorusSurface> for RevolvedForm {
    fn from(torus: &TorusSurface) -> Self {
        // A reversed parameter frame has at `(u, v)` the point that the
        // standard frame has at `(u + π, π − v)`. That is the point at
        // `(u, v)` of the profile at the negated distance.
        let major = torus.major_radius().get();
        let profile = RevolvedProfile::Circular {
            offset: if torus.parameter_frame_reversed() {
                -major
            } else {
                major
            },
            radius: torus.minor_radius().get(),
        };
        Self::new(torus.center(), torus.frame(), profile)
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{FRAC_PI_2, PI};

    use super::RevolvedForm;
    use crate::geometry::analytic::{ConeSurface, CylinderSurface, SphereSurface, TorusSurface};
    use crate::math::{Point3, Vector3};

    #[test]
    fn a_pole_is_where_the_section_lies_on_the_axis() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let axis = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);

        let sphere = SphereSurface::try_new(origin, axis, reference, 2.0).expect("sphere");
        let sphere = RevolvedForm::from(&sphere);
        assert!(sphere.is_pole(FRAC_PI_2) && sphere.is_pole(-FRAC_PI_2));
        assert!(sphere.is_pole(FRAC_PI_2 - 1.0e-8));
        assert!(!sphere.is_pole(FRAC_PI_2 - 1.0e-3) && !sphere.is_pole(0.0));

        let cone =
            ConeSurface::try_new(origin, axis, reference, 3.0, 1.0, 0.25 * PI).expect("cone");
        let cone = RevolvedForm::from(&cone);
        assert!(cone.is_pole(-3.0) && !cone.is_pole(0.0));

        let cylinder = CylinderSurface::try_new(origin, axis, reference, 1.0e-9).expect("cylinder");
        assert!(!RevolvedForm::from(&cylinder).is_pole(0.0));

        let ring = TorusSurface::try_new(origin, axis, reference, 5.0, 2.0).expect("torus");
        assert!(!RevolvedForm::from(&ring).is_pole(PI));
        let horn = TorusSurface::try_new(origin, axis, reference, 2.0, 2.0).expect("torus");
        assert!(RevolvedForm::from(&horn).is_pole(PI));
    }
}
