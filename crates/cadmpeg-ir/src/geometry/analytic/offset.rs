// SPDX-License-Identifier: Apache-2.0
//! Exact offsets of analytic surfaces.

use super::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::scalar::{NonNegativeLength, NonZeroLength, PositiveLength};
use crate::units::{FinitePoint3, OrthonormalFrame3};

impl SolvedSurfaceGeometry {
    /// The analytic surface at the signed `distance` along the oriented
    /// normal of this one. The two surfaces have equal parameters at the foot
    /// and at the end of each normal, so the result is also the cache of an
    /// offset construction.
    ///
    /// None where no analytic surface does this: the source is not a plane,
    /// cylinder, sphere, torus or circular cone, or the offset collapses or
    /// turns through its center or axis.
    #[must_use]
    pub fn analytic_offset(&self, distance: f64) -> Option<Self> {
        Some(match self {
            Self::Plane(plane) => Self::Plane(PlaneSurface::new(
                along_axis(plane.origin(), plane.frame(), distance)?,
                *plane.frame(),
            )),
            Self::Cylinder(cylinder) => Self::Cylinder(CylinderSurface::new(
                cylinder.origin(),
                *cylinder.frame(),
                PositiveLength::new(cylinder.radius().get() + distance)?,
            )),
            Self::Cone(cone) if cone.ratio().get() == 1.0 => {
                let (sine, cosine) = cone.half_angle().get().portable_sin_cos();
                let outward = if cosine < 0.0 { -distance } else { distance };
                Self::Cone(ConeSurface::new(
                    along_axis(cone.origin(), cone.frame(), -outward * sine)?,
                    *cone.frame(),
                    NonNegativeLength::new(cone.radius().get() + outward * cosine)?,
                    cone.ratio(),
                    cone.half_angle(),
                ))
            }
            // The normal of a sphere points along the frame's own direction
            // at the parameters, also where the radius is negative.
            Self::Sphere(sphere) => Self::Sphere(SphereSurface::new(
                sphere.center(),
                *sphere.frame(),
                offset_radius(sphere.radius(), distance)?,
            )),
            // The normal of a torus turns with the sign of the tube radius
            // and with the handedness of the parameters.
            Self::Torus(torus) => {
                let radius = torus.minor_radius();
                let inward = (radius.get() < 0.0) != torus.parameter_frame_reversed();
                Self::Torus(TorusSurface::with_parameter_frame_reversed(
                    torus.center(),
                    *torus.frame(),
                    torus.major_radius(),
                    offset_radius(radius, if inward { -distance } else { distance })?,
                    torus.parameter_frame_reversed(),
                ))
            }
            Self::Cone(_)
            | Self::Nurbs(_)
            | Self::Polygonal(_)
            | Self::Transformed(_)
            | Self::Unknown { .. } => return None,
        })
    }
}

fn along_axis(
    origin: FinitePoint3,
    frame: &OrthonormalFrame3,
    distance: f64,
) -> Option<FinitePoint3> {
    FinitePoint3::new(origin.get().translated(*frame.axis().as_raw(), distance))
}

/// The signed radius after an offset, none where it reaches or passes zero.
fn offset_radius(radius: NonZeroLength, distance: f64) -> Option<NonZeroLength> {
    NonZeroLength::new(radius.get() + distance)
        .filter(|offset| (offset.get() < 0.0) == (radius.get() < 0.0))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::{
        offset_surface_partials, surface_partials_solved, surface_second_partials_solved,
    };
    use crate::math::{Point3, Vector3};
    use crate::scalar::PositiveLength;

    const CENTER: Point3 = Point3 {
        x: 1.0,
        y: -2.0,
        z: 3.0,
    };
    const AXIS: Vector3 = Vector3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };
    const REFERENCE: Vector3 = Vector3 {
        x: 0.6,
        y: 0.8,
        z: 0.0,
    };

    fn cone(radius: f64, ratio: f64, half_angle: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cone(
            ConeSurface::try_new(CENTER, AXIS, REFERENCE, radius, ratio, half_angle).unwrap(),
        )
    }

    fn sphere(radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(CENTER, AXIS, REFERENCE, radius).unwrap(),
        )
    }

    fn torus(minor_radius: f64, reversed: bool) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Torus(TorusSurface::with_parameter_frame_reversed(
            FinitePoint3::new(CENTER).unwrap(),
            OrthonormalFrame3::new(AXIS, REFERENCE).unwrap(),
            PositiveLength::new(20.0).unwrap(),
            NonZeroLength::new(minor_radius).unwrap(),
            reversed,
        ))
    }

    fn cylinder(radius: f64) -> SolvedSurfaceGeometry {
        SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(CENTER, AXIS, REFERENCE, radius).unwrap(),
        )
    }

    #[test]
    fn an_offset_moves_each_parameter_point_along_its_normal() {
        let plane =
            SolvedSurfaceGeometry::Plane(PlaneSurface::try_new(CENTER, AXIS, REFERENCE).unwrap());
        for source in [
            plane,
            cylinder(10.0),
            cone(10.0, 1.0, std::f64::consts::FRAC_PI_6),
            cone(10.0, 1.0, -0.4),
            cone(10.0, 1.0, 2.8),
            sphere(10.0),
            sphere(-10.0),
            torus(5.0, false),
            torus(5.0, true),
            torus(-5.0, false),
            torus(-5.0, true),
        ] {
            for distance in [1.0, -1.0] {
                let offset = source
                    .analytic_offset(distance)
                    .expect("an analytic offset");
                for (u, v) in [(0.0, 0.0), (0.7, 0.4), (2.5, -0.9)] {
                    let standard = EvaluationAdmission::Standard;
                    let support = surface_second_partials_solved(standard, &source, u, v).unwrap();
                    let expected = offset_surface_partials(support, distance).unwrap();
                    let actual = surface_partials_solved(standard, &offset, u, v).unwrap();
                    assert!(
                        actual.point.get().distance(expected.point.get()) < 1.0e-12,
                        "{source:?} at {distance}, ({u}, {v})"
                    );
                }
            }
        }
    }

    #[test]
    fn an_offset_through_the_center_or_axis_is_no_analytic_surface() {
        for (source, distance) in [
            (cylinder(10.0), -10.0),
            (cylinder(10.0), -11.0),
            (sphere(10.0), -10.0),
            (sphere(10.0), -11.0),
            (sphere(-10.0), 11.0),
            (torus(5.0, false), -6.0),
            (torus(-5.0, false), -6.0),
            (cone(1.0, 1.0, 0.5), -2.0),
            (cone(10.0, 1.5, 0.5), 1.0),
            (SolvedSurfaceGeometry::Unknown { record: None }, 1.0),
        ] {
            assert_eq!(source.analytic_offset(distance), None, "{source:?}");
        }
    }

    #[test]
    fn an_offset_keeps_a_cone_whose_section_shrinks_to_its_apex() {
        let half_angle = std::f64::consts::FRAC_PI_6;
        let offset = cone(half_angle.portable_cos(), 1.0, half_angle)
            .analytic_offset(-1.0)
            .expect("a cone from its apex");
        let SolvedSurfaceGeometry::Cone(offset) = offset else {
            panic!("a cone has a conical offset");
        };
        assert_eq!(offset.radius().get(), 0.0);
    }
}
