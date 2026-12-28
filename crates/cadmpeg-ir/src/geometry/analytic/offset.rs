// SPDX-License-Identifier: Apache-2.0
//! Exact offsets of analytic surfaces, and the distance between two of them.

use super::{ConeSurface, CylinderSurface, PlaneSurface, SphereSurface, TorusSurface};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::Vector3;
use crate::scalar::{Angle, NonNegativeLength, NonZeroLength, PositiveLength};
use crate::units::{FinitePoint3, OrthonormalFrame3};

/// Rounding steps of the largest term within which an origin lies on the
/// offset construction.
const OFFSET_ROUNDING_STEPS: f64 = 64.0;

impl SolvedSurfaceGeometry {
    /// The analytic surface at the signed `distance` along the oriented
    /// normal of this one. The two surfaces have equal parameters at the foot
    /// and at the end of each normal, so the result is also the cache of an
    /// offset construction.
    ///
    /// An offset past an axis or a center keeps the parameters: the reference
    /// of a cylinder and of a cone turns about, and the radius of a sphere and
    /// of a tube changes its sign.
    ///
    /// None where no analytic surface does this: the source is not a plane,
    /// cylinder, sphere, torus or circular cone, or the offset is the axis, the
    /// center or the center line.
    #[must_use]
    pub fn analytic_offset(&self, distance: f64) -> Option<Self> {
        Some(match self {
            Self::Plane(plane) => Self::Plane(PlaneSurface::new(
                along_axis(plane.origin(), plane.frame(), distance)?,
                *plane.frame(),
            )),
            Self::Cylinder(cylinder) => {
                let radius = cylinder.radius().get() + distance;
                Self::Cylinder(CylinderSurface::new(
                    cylinder.origin(),
                    turned_about(cylinder.frame(), radius < 0.0),
                    PositiveLength::new(radius.abs())?,
                ))
            }
            Self::Cone(cone) if cone.ratio().get() == 1.0 => {
                let (sine, cosine) = cone.half_angle().get().portable_sin_cos();
                let outward = turned(distance, cosine < 0.0);
                let radius = cone.radius().get() + outward * cosine;
                let past_axis = radius < 0.0;
                Self::Cone(ConeSurface::new(
                    along_axis(cone.origin(), cone.frame(), -outward * sine)?,
                    turned_about(cone.frame(), past_axis),
                    NonNegativeLength::new(radius.abs())?,
                    cone.ratio(),
                    Angle::new(turned(cone.half_angle().get(), past_axis))?,
                ))
            }
            Self::Sphere(sphere) => Self::Sphere(SphereSurface::new(
                sphere.center(),
                *sphere.frame(),
                NonZeroLength::new(sphere.radius().get() + distance)?,
            )),
            Self::Torus(torus) => {
                let radius = torus.minor_radius();
                let growth = turned(distance, normal_opposes_tube(torus));
                Self::Torus(TorusSurface::with_parameter_frame_reversed(
                    torus.center(),
                    *torus.frame(),
                    torus.major_radius(),
                    NonZeroLength::new(radius.get() + growth)?,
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

    /// The signed distance along the oriented normal of this surface at which
    /// `offset` is its [`Self::analytic_offset`].
    ///
    /// None where the offset passes an axis or a center, and where the two are
    /// not such a pair with equal parameters: the frames, half angles, major radii and handedness are equal, and the
    /// origins differ along the axis as the distance states. A torus whose tube
    /// reaches its axis has none, because its offset passes through itself.
    #[must_use]
    pub fn analytic_offset_distance(&self, offset: &Self) -> Option<f64> {
        match (self, offset) {
            (Self::Plane(from), Self::Plane(to)) if from.frame() == to.frame() => {
                let (distance, lateral) = axial_parts(from.frame(), from.origin(), to.origin());
                let scale = largest_term([from.origin(), to.origin()], &[distance]);
                (lateral.norm() <= OFFSET_ROUNDING_STEPS * f64::EPSILON * scale).then_some(distance)
            }
            (Self::Cylinder(from), Self::Cylinder(to))
                if from.origin() == to.origin() && from.frame() == to.frame() =>
            {
                Some(to.radius().get() - from.radius().get())
            }
            (Self::Cone(from), Self::Cone(to))
                if from.frame() == to.frame()
                    && from.ratio().get() == 1.0
                    && to.ratio().get() == 1.0
                    && from.half_angle() == to.half_angle() =>
            {
                let (sine, cosine) = from.half_angle().get().portable_sin_cos();
                let (axial, lateral) = axial_parts(from.frame(), from.origin(), to.origin());
                let (start, end) = (from.radius().get(), to.radius().get());
                let radial = end - start;
                let outward = radial * cosine - axial * sine;
                let along_ruling = radial * sine + axial * cosine;
                let scale = largest_term(
                    [from.origin(), to.origin()],
                    &[start, end, axial, outward, along_ruling],
                );
                let tolerance = OFFSET_ROUNDING_STEPS * f64::EPSILON * scale;
                (outward.is_finite()
                    && lateral.norm() <= tolerance
                    && along_ruling.abs() <= tolerance)
                    .then_some(turned(outward, cosine < 0.0))
            }
            (Self::Sphere(from), Self::Sphere(to))
                if from.center() == to.center() && from.frame() == to.frame() =>
            {
                radius_difference(from.radius(), to.radius())
            }
            (Self::Torus(from), Self::Torus(to))
                if from.center() == to.center()
                    && from.frame() == to.frame()
                    && from.parameter_frame_reversed() == to.parameter_frame_reversed()
                    && from.major_radius() == to.major_radius()
                    && [from, to].into_iter().all(|torus| {
                        torus.major_radius().get() > torus.minor_radius().get().abs()
                    }) =>
            {
                let growth = radius_difference(from.minor_radius(), to.minor_radius())?;
                Some(turned(growth, normal_opposes_tube(from)))
            }
            _ => None,
        }
    }
}

/// The way from `from` to `to` along the axis of `frame`, and the rest of it.
fn axial_parts(frame: &OrthonormalFrame3, from: FinitePoint3, to: FinitePoint3) -> (f64, Vector3) {
    let axis = *frame.axis().as_raw();
    let way = to.get().vector_from(from.get());
    let axial = way.dot(axis);
    (axial, way - axis.scale(axial))
}

/// The largest magnitude of the terms, at least one millimetre.
fn largest_term(origins: [FinitePoint3; 2], terms: &[f64]) -> f64 {
    origins
        .iter()
        .flat_map(|origin| [origin.x, origin.y, origin.z])
        .chain(terms.iter().copied())
        .fold(1.0, |largest, term| largest.max(term.abs()))
}

/// The difference of two signed radii with one sign.
fn radius_difference(from: NonZeroLength, to: NonZeroLength) -> Option<f64> {
    let (from, to) = (from.get(), to.get());
    ((from < 0.0) == (to < 0.0)).then_some(to - from)
}

/// Whether the oriented normal of a torus is opposite to the direction of its tube
/// radius: it turns with the sign of the radius and with the handedness of the
/// parameters.
fn normal_opposes_tube(torus: &TorusSurface) -> bool {
    (torus.minor_radius().get() < 0.0) != torus.parameter_frame_reversed()
}

fn turned(distance: f64, opposite: bool) -> f64 {
    if opposite {
        -distance
    } else {
        distance
    }
}

fn along_axis(
    origin: FinitePoint3,
    frame: &OrthonormalFrame3,
    distance: f64,
) -> Option<FinitePoint3> {
    FinitePoint3::new(origin.get().translated(*frame.axis().as_raw(), distance))
}

/// `frame`, with its reference turned about its axis by a half turn where
/// `half_turn` holds.
fn turned_about(frame: &OrthonormalFrame3, half_turn: bool) -> OrthonormalFrame3 {
    if half_turn {
        frame.with_reference_reversed()
    } else {
        *frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::admission::EvaluationAdmission;
    use crate::eval::{offset_surface_partials, surface_partials, surface_second_partials};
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

    fn assert_moves_along_normals(source: &SolvedSurfaceGeometry, distance: f64) {
        let offset = source
            .analytic_offset(distance)
            .expect("an analytic offset");
        for (u, v) in [(0.0, 0.0), (0.7, 0.4), (2.5, -0.9)] {
            let standard = EvaluationAdmission::Standard;
            let support = surface_second_partials(standard, source, u, v).unwrap();
            let expected = offset_surface_partials(support, distance).unwrap();
            let actual = surface_partials(standard, &offset, u, v).unwrap();
            assert!(
                actual.point.get().distance(expected.point.get()) < 1.0e-12,
                "{source:?} at {distance}, ({u}, {v})"
            );
        }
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
                let back = source.analytic_offset_distance(&offset);
                assert!(
                    back.is_some_and(|back| (back - distance).abs() < 1.0e-13),
                    "{source:?} at {distance} gives {back:?}"
                );
                assert_moves_along_normals(&source, distance);
            }
        }
    }

    #[test]
    fn an_offset_past_the_center_or_axis_keeps_the_parameters_of_its_source() {
        for (source, distance) in [
            (cylinder(10.0), -11.0),
            (sphere(10.0), -11.0),
            (sphere(-10.0), 11.0),
            (torus(5.0, false), -6.0),
            (torus(-5.0, false), -6.0),
            (torus(5.0, true), 6.0),
            (cone(1.0, 1.0, 0.5), -2.0),
            (cone(1.0, 1.0, -0.5), -2.0),
            (cone(1.0, 1.0, 2.8), -2.0),
        ] {
            assert_moves_along_normals(&source, distance);
        }
    }

    #[test]
    fn an_offset_onto_the_center_or_axis_is_no_analytic_surface() {
        for (source, distance) in [
            (cylinder(10.0), -10.0),
            (sphere(10.0), -10.0),
            (torus(5.0, false), -5.0),
            (cone(10.0, 1.5, 0.5), 1.0),
            (SolvedSurfaceGeometry::Unknown { record: None }, 1.0),
        ] {
            assert_eq!(source.analytic_offset(distance), None, "{source:?}");
        }
    }

    #[test]
    fn a_surface_with_other_parameters_is_no_offset() {
        let half_angle = std::f64::consts::FRAC_PI_6;
        let source = cone(4.0, 1.0, half_angle);
        let offset = source.analytic_offset(2.0).expect("an analytic offset");
        assert_ne!(offset, source);
        let SolvedSurfaceGeometry::Cone(offset) = offset else {
            panic!("a cone has a conical offset");
        };
        let moved = |way: Vector3| {
            SolvedSurfaceGeometry::Cone(ConeSurface::new(
                FinitePoint3::new(offset.origin().get().translated(way, 1.0)).unwrap(),
                *offset.frame(),
                offset.radius(),
                offset.ratio(),
                offset.half_angle(),
            ))
        };
        for (source, other) in [
            (source.clone(), moved(Vector3::new(0.1, 0.0, 0.0))),
            (source, moved(Vector3::new(0.0, 0.0, 0.1))),
            (cone(4.0, 1.0, half_angle), cone(4.0, 0.5, half_angle)),
            (cone(4.0, 1.0, half_angle), cone(4.0, 1.0, 0.4)),
            (sphere(4.0), sphere(-6.5)),
            (torus(2.0, false), torus(-3.5, false)),
            (torus(2.0, false), torus(3.5, true)),
            (torus(2.0, false), torus(20.0, false)),
            (sphere(4.0), cylinder(5.0)),
        ] {
            assert_eq!(source.analytic_offset_distance(&other), None, "{other:?}");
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
